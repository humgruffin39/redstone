//! `Enderman`: a neutral mob that picks up and puts down blocks, teleports away from
//! daylight, water and projectiles, and turns on a player who stares at it.

use crate::Sim;
use crate::entity::{ClipBlock, ClipFluid, EntityKind};
use crate::goal_basics;
use crate::level::flag;
use crate::living::{DamageSource, Modifier, Operation, Slot};
use crate::loot::LootParams;
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{
    FloatGoal, HurtByTargetGoal, LookAtPlayerGoal, MeleeAttackGoal, NearestAttackableTargetGoal, RandomLookAroundGoal,
    RandomStrollGoal, ResetUniversalAngerTargetGoal, TargetGoal, bright_outside, item_in_tag,
};
use crate::mob::sensing::Targeting;
use crate::mob::util::reduced_tick_delay;
use crate::projectile::Throwable;
use crate::mob::{EntityFilter, MobExt, MobKind};
use crate::vibration::{Context, GameEvent, Source};
use crate::world::Stack;
use rdk_core::Pos;
use rdk_core::data::StateId;
use std::any::Any;

/// `minecraft:enderman`.
#[derive(Debug)]
pub struct Enderman;

/// What an enderman keeps.
#[derive(Clone, Debug, Default)]
pub struct EndermanExt {
    /// `DATA_CARRY_STATE`.
    pub carried: Option<StateId>,
    /// `DATA_CREEPY`: it has a target.
    pub creepy: bool,
    /// `DATA_STARED_AT`.
    pub stared_at: bool,
    /// `targetChangeTime`, in its ticks.
    pub target_change_time: u32,
}

impl MobExt for EndermanExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// `SPEED_MODIFIER_ATTACKING_ID`.
const ATTACKING: &str = "minecraft:attacking";

impl Sim {
    /// The enderman state of the mob with id `uid`.
    pub fn enderman_by_id(&self, uid: u64) -> Option<&EndermanExt> {
        self.mob_ext::<EndermanExt>(self.index_of(uid)?)
    }

    /// `Enderman.setCarriedBlock`, as a command or a test would set it.
    pub fn enderman_set_carried(&mut self, uid: u64, state: Option<StateId>) {
        if let Some(e) = self.index_of(uid).and_then(|i| self.mob_ext_mut::<EndermanExt>(i)) {
            e.carried = state;
        }
    }

    fn enderman(&self, i: usize) -> Option<&EndermanExt> {
        self.mob_ext::<EndermanExt>(i)
    }

    fn enderman_mut(&mut self, i: usize) -> Option<&mut EndermanExt> {
        self.mob_ext_mut::<EndermanExt>(i)
    }

    /// `Enderman.isBeingStaredBy`: a player with no carved pumpkin (`#gaze_disguise_equipment`)
    /// on whose look the enderman's eyes lie, within a cone narrowing with distance, in sight.
    fn enderman_stared_by(&self, i: usize, player: usize) -> bool {
        if !self.is_living(player) {
            return false;
        }
        let pl = self.living(player);
        if pl.item(Slot::Head).is_some_and(|st| item_in_tag(self, st, "minecraft:gaze_disguise_equipment")) {
            return false;
        }
        // `isLookingAtMe(player, 0.025, true, false, getEyeY())`.
        let look = normalize(crate::shooter::view_vector(pl.x_rot, pl.y_rot));
        let (me, them) = (self.entities[i].pos, self.entities[player].pos);
        let gaze = self.eye_y(i);
        let eye = self.eye_y(player);
        let d = [me[0] - them[0], gaze - eye, me[2] - them[2]];
        let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let d = normalize(d);
        let dot = look[0] * d[0] + look[1] * d[1] + look[2] * d[2];
        if !(dot > 1.0 - 0.025 / dist) {
            return false;
        }
        // `hasLineOfSight(this, COLLIDER, NONE, gazeHeight)`.
        let from = [them[0], eye, them[2]];
        let to = [me[0], gaze, me[2]];
        let (dx, dy, dz) = (to[0] - from[0], to[1] - from[1], to[2] - from[2]);
        if (dx * dx + dy * dy + dz * dz).sqrt() > 128.0 {
            return false;
        }
        let ctx = self.coll_ctx(player);
        self.clip(from, to, ClipBlock::Collider, ClipFluid::None, &ctx).is_none()
    }

    /// `Enderman.teleport()`: anywhere within 32 across and 32 up or down.
    pub(crate) fn enderman_teleport(&mut self, i: usize) -> bool {
        if !self.is_alive(i) {
            return false;
        }
        let p = self.entities[i].pos;
        let r = &mut self.entities[i].random;
        // RANDOM: `this.getX() + (this.random.nextDouble() - 0.5) * 64.0`, then
        // `this.getY() + (this.random.nextInt(64) - 32)`, then the same for z.
        let x = p[0] + (r.next_double() - 0.5) * 64.0;
        let y = p[1] + (r.next_int(64) - 32) as f64;
        let z = p[2] + (r.next_double() - 0.5) * 64.0;
        self.enderman_teleport_to(i, [x, y, z])
    }

    /// `Enderman.teleportTowards`: to within 4 of the point 16 short of the entity.
    fn enderman_teleport_towards(&mut self, i: usize, j: usize) -> bool {
        let (me, them) = (self.entities[i].pos, self.entities[j].pos);
        let h = self.entities[i].size().1 as f64;
        let dir = normalize([me[0] - them[0], me[1] + h * 0.5 - self.eye_y(j), me[2] - them[2]]);
        let r = &mut self.entities[i].random;
        // RANDOM: `(this.random.nextDouble() - 0.5) * 8.0` for x, `this.random.nextInt(16) - 8`
        // for y, then x's again for z.
        let x = me[0] + (r.next_double() - 0.5) * 8.0 - dir[0] * 16.0;
        let y = me[1] + (r.next_int(16) - 8) as f64 - dir[1] * 16.0;
        let z = me[2] + (r.next_double() - 0.5) * 8.0 - dir[2] * 16.0;
        self.enderman_teleport_to(i, [x, y, z])
    }

    /// `Enderman.teleport(x, y, z)`: `randomTeleport` avoiding `#enderman_does_not_teleport_to`,
    /// with a teleport game event where it was.
    fn enderman_teleport_to(&mut self, i: usize, at: [f64; 3]) -> bool {
        if self.entities[i].vehicle.is_some() {
            return false;
        }
        let old = self.entities[i].pos;
        let done = self.random_teleport(i, at, |sim, s| sim.p.info(s).has_tag("minecraft:enderman_does_not_teleport_to"));
        if done {
            let uid = self.entities[i].uid;
            self.game_event(GameEvent::Teleport, old, Context::of(Some(Source::Entity(uid)), None));
            // The particles and sounds draw nothing on the server.
        }
        done
    }

    /// `LivingEntity.randomTeleport`: down from the point to the first block entities may stand
    /// on (`#entities_can_teleport_to`), and there if it fits, out of liquid and away from the
    /// blocks it avoids, inside the world border; nowhere in a
    /// chunk that is not loaded.
    pub(crate) fn random_teleport(&mut self, i: usize, at: [f64; 3], invalid: fn(&Sim, StateId) -> bool) -> bool {
        let mut y = at[1];
        let at = self.border.clamp(at);
        let mut pos = Pos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
        if !self.has_chunk_at(pos) {
            return false;
        }
        while pos.y > self.min_y() {
            pos = pos.below();
            let s = self.get(pos);
            if self.p.info(s).has_tag("minecraft:entities_can_teleport_to") {
                return self.check_position_and_teleport(i, [at[0], y, at[2]], invalid, s);
            }
            y -= 1.0;
        }
        false
    }

    /// `LivingEntity.checkPositionAndTeleport`.
    fn check_position_and_teleport(&mut self, i: usize, at: [f64; 3], invalid: fn(&Sim, StateId) -> bool, s: StateId) -> bool {
        if invalid(self, s) {
            return false;
        }
        let (w, h) = self.entities[i].size();
        let (w, h) = (w as f64, h as f64);
        let b = [at[0] - w / 2.0, at[1], at[2] - w / 2.0, at[0] + w / 2.0, at[1] + h, at[2] + w / 2.0];
        if !self.no_collision(&b, &crate::projectile::empty_ctx()) || self.contains_any_liquid(&b) {
            return false;
        }
        // `findBlocksIn(aabb).filterState(isInvalidPosition).anyMatched()`.
        let lo = Pos::new(b[0].floor() as i32, b[1].floor() as i32, b[2].floor() as i32);
        let hi = Pos::new(b[3].floor() as i32, b[4].floor() as i32, b[5].floor() as i32);
        if !self.find_blocks_in(lo, hi, |s| invalid(self, s)).is_empty() {
            return false;
        }
        // `Enderman.canRandomlyTeleportTo`: not onto water. Others go anywhere.
        let below = Pos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32).below();
        let bs = self.get(below);
        let enderman = self.is_living(i) && self.living(i).id == "minecraft:enderman";
        if enderman && self.fluid(bs).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water) {
            return false;
        }
        // `teleportTo(x, y, z)`.
        self.set_entity_pos(i, at);
        self.entities[i].old_pos = at;
        if self.is_mob(i) {
            self.mob_nav_stop(i);
        }
        true
    }

    /// What chorus fruit does to living entity `i`, for tests.
    #[doc(hidden)]
    pub fn eat_chorus_fruit(&mut self, i: usize) -> bool {
        self.consume_teleport_randomly(i)
    }

    /// `TeleportRandomlyConsumeEffect.apply` with its default 16 blocks (`CHORUS_FRUIT`): up to
    /// 16 tries at a place within 8 of it each way.
    pub(crate) fn consume_teleport_randomly(&mut self, i: usize) -> bool {
        let at = self.entities[i].block_pos();
        self.chance(at, "where chorus fruit takes its eater is drawn by chance");
        for _ in 0..16 {
            let p = self.entities[i].pos;
            let r = &mut self.entities[i].random;
            // RANDOM: `(user.getRandom().nextDouble() - 0.5) * this.diameter` for x, y and z.
            let x = p[0] + (r.next_double() - 0.5) * 16.0;
            let y = p[1] + (r.next_double() - 0.5) * 16.0;
            let z = p[2] + (r.next_double() - 0.5) * 16.0;
            let top = self.min_y() + self.dimension_type().logical_height - 1;
            let y = y.clamp(self.min_y() as f64, top as f64);
            self.entity_stop_riding(i);
            let old = self.entities[i].pos;
            let avoid = |sim: &Sim, s: StateId| sim.p.info(s).has_tag("minecraft:consumable_does_not_teleport_to");
            if self.random_teleport(i, [x, y, z], avoid) {
                let uid = self.entities[i].uid;
                self.game_event(GameEvent::Teleport, old, Context::of(Some(Source::Entity(uid)), None));
                self.entities[i].fall_distance = 0.0;
                self.reset_impulse(i);
                return true;
            }
        }
        false
    }

    /// `Enderman.repeatedlyTryToTeleport`: up to 64 tries.
    fn enderman_repeatedly_try_to_teleport(&mut self, i: usize) {
        if self.entities[i].vehicle.is_some() {
            return;
        }
        for _ in 0..64 {
            if self.enderman_teleport(i) {
                return;
            }
        }
    }
}

/// `Vec3.normalize`.
fn normalize(v: [f64; 3]) -> [f64; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len < 1.0e-5 { [0.0; 3] } else { [v[0] / len, v[1] / len, v[2] / len] }
}

/// `Enderman.EndermanFreezeWhenLookedAt`: stared at by its target player within 16, it stops
/// and looks back.
#[derive(Clone, Debug, Default)]
pub struct EndermanFreezeWhenLookedAt {
    target: Option<u64>,
}

impl Goal for EndermanFreezeWhenLookedAt {
    goal_basics!("EndermanFreezeWhenLookedAt");

    fn flags(&self) -> Flags {
        Flags::JUMP | Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let t = sim.mob_target(me);
        self.target = t.map(|t| sim.entities[t].uid);
        match t {
            Some(t) if sim.is_player(t) => !(sim.dist_sqr_between(t, me) > 256.0) && sim.enderman_stared_by(me, t),
            _ => false,
        }
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_nav_stop(me);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        if let Some(t) = self.target.and_then(|u| sim.index_of(u)) {
            let p = sim.entities[t].pos;
            let at = [p[0], sim.eye_y(t), p[2]];
            sim.mob_look_at(me, at);
        }
    }
}

/// `Enderman.EndermanLeaveBlockGoal`: now and then it puts its block down near it.
#[derive(Clone, Debug, Default)]
pub struct EndermanLeaveBlockGoal;

impl Goal for EndermanLeaveBlockGoal {
    goal_basics!("EndermanLeaveBlockGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if sim.enderman(me).is_none_or(|e| e.carried.is_none()) || !sim.rule_on("mob_griefing", true) {
            return false;
        }
        // RANDOM: `this.enderman.getRandom().nextInt(reducedTickDelay(2000)) == 0`.
        sim.entities[me].random.next_int(reduced_tick_delay(2000)) == 0
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let p = sim.entities[me].pos;
        let r = &mut sim.entities[me].random;
        // RANDOM: `Mth.floor(getX() - 1.0 + random.nextDouble() * 2.0)`, then
        // `Mth.floor(getY() + random.nextDouble() * 2.0)`, then z as x.
        let xt = (p[0] - 1.0 + r.next_double() * 2.0).floor() as i32;
        let yt = (p[1] + r.next_double() * 2.0).floor() as i32;
        let zt = (p[2] - 1.0 + r.next_double() * 2.0).floor() as i32;
        let pos = Pos::new(xt, yt, zt);
        let target = sim.get(pos);
        let below = pos.below();
        let below_state = sim.get(below);
        let Some(carried) = sim.enderman(me).and_then(|e| e.carried) else { return };
        let carried = sim.update_from_neighbour_shapes(carried, pos);
        // `canPlaceBlock`; the game data has collision shapes, a full one being one whole box.
        let bedrock = sim.p.info(below_state).id == "minecraft:bedrock";
        let full = sim.p.data.boxes(below_state) == [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]]
            && sim.open_shulker_shape(below).is_none();
        let cube = [xt as f64, yt as f64, zt as f64, xt as f64 + 1.0, yt as f64 + 1.0, zt as f64 + 1.0];
        let me_ptr: *const _ = &sim.entities[me];
        let can = sim.is_air(target)
            && !sim.is_air(below_state)
            && !bedrock
            && full
            && sim.can_survive(carried, pos)
            && sim.entities_in(&cube, |o| !std::ptr::eq(o, me_ptr)).is_empty();
        if can {
            sim.set_block(pos, carried, flag::ALL);
            let uid = sim.entities[me].uid;
            sim.game_event_at(GameEvent::BlockPlace, pos, Context::of(Some(Source::Entity(uid)), Some(carried)));
            if let Some(e) = sim.enderman_mut(me) {
                e.carried = None;
            }
        }
    }
}

/// `Enderman.EndermanTakeBlockGoal`: now and then it picks up a holdable block near it that it
/// can reach.
#[derive(Clone, Debug, Default)]
pub struct EndermanTakeBlockGoal;

impl Goal for EndermanTakeBlockGoal {
    goal_basics!("EndermanTakeBlockGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if sim.enderman(me).is_none_or(|e| e.carried.is_some()) || !sim.rule_on("mob_griefing", true) {
            return false;
        }
        // RANDOM: `this.enderman.getRandom().nextInt(reducedTickDelay(20)) == 0`.
        sim.entities[me].random.next_int(reduced_tick_delay(20)) == 0
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let p = sim.entities[me].pos;
        let r = &mut sim.entities[me].random;
        // RANDOM: `Mth.floor(getX() - 2.0 + random.nextDouble() * 4.0)`, then
        // `Mth.floor(getY() + random.nextDouble() * 3.0)`, then z as x.
        let xt = (p[0] - 2.0 + r.next_double() * 4.0).floor() as i32;
        let yt = (p[1] + r.next_double() * 3.0).floor() as i32;
        let zt = (p[2] - 2.0 + r.next_double() * 4.0).floor() as i32;
        let pos = Pos::new(xt, yt, zt);
        let state = sim.get(pos);
        let b = sim.entities[me].block_pos();
        let from = [b.x as f64 + 0.5, yt as f64 + 0.5, b.z as f64 + 0.5];
        let to = [xt as f64 + 0.5, yt as f64 + 0.5, zt as f64 + 0.5];
        // `level.clip(.., OUTLINE, NONE, ..)`: the game data has no outline shapes, so the
        // collision shapes stand in. A miss reports the end's block, the target itself.
        let ctx = sim.coll_ctx(me);
        let reachable = sim.clip(from, to, ClipBlock::Collider, ClipFluid::None, &ctx).is_none_or(|hit| hit == pos);
        if sim.p.info(state).has_tag("minecraft:enderman_holdable") && reachable {
            sim.remove_block(pos, false);
            let uid = sim.entities[me].uid;
            sim.game_event_at(GameEvent::BlockDestroy, pos, Context::of(Some(Source::Entity(uid)), Some(state)));
            // `blockState.getBlock().defaultBlockState()`.
            let block = sim.p.info(state).id.clone();
            let default = sim.p.data.block_index(&block).map(|k| sim.p.data.blocks[k as usize].default_state);
            if let Some(e) = sim.enderman_mut(me) {
                e.carried = default;
            }
        }
    }
}

/// `Enderman.EndermanLookForPlayerGoal`: a player who stares at it (or that it is angry at)
/// becomes its target after a moment; a target staring at it close sends it away, and one far
/// off draws it near.
#[derive(Clone, Debug)]
pub struct EndermanLookForPlayerGoal {
    pub base: NearestAttackableTargetGoal,
    pending_target: Option<u64>,
    aggro_time: i32,
    teleport_time: i32,
}

impl EndermanLookForPlayerGoal {
    pub fn new() -> EndermanLookForPlayerGoal {
        let selector: crate::mob::sensing::TargetSelector = |sim, me, j| me.is_some_and(|me| sim.neutral_angry_at(me, j));
        EndermanLookForPlayerGoal {
            base: NearestAttackableTargetGoal::with(EntityFilter::Player, 10, false, false, Some(selector)),
            pending_target: None,
            aggro_time: 0,
            teleport_time: 0,
        }
    }

    /// `isAngerInducing`: it stares, or the enderman is angry at it, and it does not ride the
    /// enderman.
    fn anger_inducing(sim: &Sim, me: usize, j: usize) -> bool {
        (sim.enderman_stared_by(me, j) || sim.neutral_angry_at(me, j)) && !sim.has_indirect_passenger(me, j)
    }
}

impl Default for EndermanLookForPlayerGoal {
    fn default() -> EndermanLookForPlayerGoal {
        EndermanLookForPlayerGoal::new()
    }
}

impl Goal for EndermanLookForPlayerGoal {
    goal_basics!("EndermanLookForPlayerGoal");

    fn flags(&self) -> Flags {
        Flags::TARGET
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        // `startAggroTargetConditions.range(getFollowDistance())`, from its feet.
        let mut t = Targeting::combat().range(TargetGoal::follow_distance(sim, me));
        t.selector = Some(|sim, me, j| me.is_some_and(|me| EndermanLookForPlayerGoal::anger_inducing(sim, me, j)));
        let at = sim.entities[me].pos;
        let found = sim.nearest_player_targeted(&t, Some(me), at);
        self.pending_target = found.map(|j| sim.entities[j].uid);
        self.pending_target.is_some()
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.aggro_time = reduced_tick_delay(5);
        self.teleport_time = 0;
        if let Some(e) = sim.enderman_mut(me) {
            e.stared_at = true;
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.pending_target = None;
        self.base.stop(sim, me);
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if let Some(u) = self.pending_target {
            let Some(p) = sim.index_of(u) else { return false };
            if !EndermanLookForPlayerGoal::anger_inducing(sim, me, p) {
                return false;
            }
            sim.mob_turn_to(me, p, 10.0, 10.0);
            return true;
        }
        if let Some(t) = self.base.target.and_then(|u| sim.index_of(u)) {
            if sim.has_indirect_passenger(me, t) {
                return false;
            }
            let cont = Targeting::combat().ignore_line_of_sight();
            if sim.targeting_test(&cont, Some(me), t) {
                return true;
            }
        }
        self.base.can_continue_to_use(sim, me)
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        if sim.mob_target(me).is_none() {
            self.base.target = None;
        }
        if let Some(u) = self.pending_target {
            self.aggro_time -= 1;
            if self.aggro_time <= 0 {
                self.base.target = Some(u);
                self.pending_target = None;
                self.base.start(sim, me);
            }
            return;
        }
        if let Some(t) = self.base.target.and_then(|u| sim.index_of(u))
            && sim.entities[me].vehicle.is_none()
        {
            if sim.enderman_stared_by(me, t) {
                if sim.dist_sqr_between(t, me) < 16.0 {
                    sim.enderman_teleport(me);
                }
                self.teleport_time = 0;
            } else if sim.dist_sqr_between(t, me) > 256.0 && {
                let due = self.teleport_time >= reduced_tick_delay(30);
                self.teleport_time += 1;
                due
            } && sim.enderman_teleport_towards(me, t)
            {
                self.teleport_time = 0;
            }
        }
    }
}

impl MobKind for Enderman {
    /// `Enderman.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let float = FloatGoal::new(sim, i);
        let m = sim.mob_mut(i);
        m.goals.add(0, float);
        m.goals.add(1, EndermanFreezeWhenLookedAt::default());
        m.goals.add(2, MeleeAttackGoal::new(1.0, false));
        m.goals.add(7, RandomStrollGoal::water_avoiding_with(1.0, 0.0));
        m.goals.add(8, LookAtPlayerGoal::new(EntityFilter::Player, 8.0));
        m.goals.add(8, RandomLookAroundGoal::new());
        m.goals.add(10, EndermanLeaveBlockGoal);
        m.goals.add(11, EndermanTakeBlockGoal);
        m.targets.add(1, EndermanLookForPlayerGoal::new());
        m.targets.add(2, HurtByTargetGoal::new(Vec::new()));
        m.targets.add(3, NearestAttackableTargetGoal::with(EntityFilter::Type("minecraft:endermite"), 10, true, false, None));
        m.targets.add(4, ResetUniversalAngerTargetGoal::new(false));
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(EndermanExt::default()))
    }

    /// `Enderman.getWalkTargetValue`: every place is as good.
    fn walk_target_value(&self, _sim: &Sim, _i: usize, _pos: Pos) -> f32 {
        0.0
    }

    /// `Enderman.setTarget`: a target makes it faster (`attacking`, +0.15) and creepy.
    fn set_target(&self, sim: &mut Sim, i: usize, target: Option<usize>) {
        sim.mob_set_target_default(i, target);
        let ticks = sim.entities[i].ticks;
        let attrs = &mut sim.living_mut(i).attributes;
        match target {
            None => {
                attrs.remove_modifier("minecraft:movement_speed", ATTACKING);
            }
            Some(_) => {
                if attrs.modifier("minecraft:movement_speed", ATTACKING).is_none() {
                    attrs.add_modifier(
                        "minecraft:movement_speed",
                        Modifier { id: ATTACKING.into(), amount: 0.15f32 as f64, op: Operation::AddValue },
                    );
                }
            }
        }
        if let Some(e) = sim.enderman_mut(i) {
            match target {
                None => {
                    e.target_change_time = 0;
                    e.creepy = false;
                    e.stared_at = false;
                }
                Some(_) => {
                    e.target_change_time = ticks;
                    e.creepy = true;
                }
            }
        }
    }

    /// `Enderman.startPersistentAngerTimer`: 20 to 39 seconds.
    fn start_persistent_anger_timer(&self, sim: &mut Sim, i: usize) {
        // RANDOM: `PERSISTENT_ANGER_TIME.sample(this.random)`, `nextInt(381) + 400`.
        let t = sim.entities[i].random.next_int(381) + 400;
        sim.neutral_set_time_to_remain_angry(i, t as i64);
    }

    /// `Enderman.aiStep` before `Monster`'s: it never jumps of itself, and its anger runs out.
    fn ai_step_pre(&self, sim: &mut Sim, i: usize) {
        sim.living_mut(i).jumping = false;
        sim.neutral_update_persistent_anger(i, true);
    }

    /// `Enderman.isSensitiveToWater`.
    fn sensitive_to_water(&self) -> bool {
        true
    }

    /// `Enderman.customServerAiStep`: in bright daylight under the sky, long after a target
    /// change, it may drop its target and teleport.
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        let ticks = sim.entities[i].ticks;
        let changed = sim.enderman(i).map_or(0, |e| e.target_change_time);
        if bright_outside(sim) && ticks >= changed + 600 {
            let br = sim.entity_light_magic_value(i);
            let b = sim.entities[i].block_pos();
            // RANDOM: `this.random.nextFloat() * 30.0F < (br - 0.4F) * 2.0F`, after the light
            // and sky tests.
            if br > 0.5 && sim.can_see_sky(b) && sim.entities[i].random.next_float() * 30.0 < (br - 0.4) * 2.0 {
                sim.mob_set_target(i, None);
                sim.enderman_teleport(i);
            }
        }
    }

    /// `Enderman.hurtServer`: projectiles never hit it and send it away; a thrown potion hurts
    /// only if it is water; anything else hurts, and unless a living thing did it, it
    /// teleports nine times in ten.
    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        if sim.living_invulnerable_to(i, src) {
            return false;
        }
        let direct = src.direct.and_then(|u| sim.index_of(u));
        let potion = direct.and_then(|d| match &sim.entities[d].kind {
            EntityKind::Thrown { what: Throwable::SplashPotion | Throwable::LingeringPotion, stack } => Some(stack.clone()),
            _ => None,
        });
        if src.is("minecraft:is_projectile") && sim.entities[i].vehicle.is_none() {
            sim.enderman_repeatedly_try_to_teleport(i);
            return false;
        }
        if let Some(stack) = potion {
            // `hurtWithCleanWater`: `#hurts_water_sensitive_entities` holds water alone.
            let water = is_water_potion(&stack);
            let hurt = water && sim.living_hurt_server(i, src, amount);
            sim.enderman_repeatedly_try_to_teleport(i);
            return hurt;
        }
        let result = sim.living_hurt_server(i, src, amount);
        let by_living = src.causing.and_then(|u| sim.index_of(u)).is_some_and(|j| sim.is_living(j));
        // RANDOM: `this.random.nextInt(10) != 0` when no living thing did it.
        if !by_living && sim.entities[i].random.next_int(10) != 0 {
            sim.enderman_teleport(i);
        }
        result
    }

    /// `Enderman.dropCustomDeathLoot`: the block it carries, as a diamond axe enchanted from
    /// `ENDERMAN_LOOT_DROP` (silk touch) on its own generator would break it.
    fn drop_custom_death_loot(&self, sim: &mut Sim, i: usize, _src: &DamageSource) {
        let Some(carried) = sim.enderman(i).and_then(|e| e.carried) else { return };
        let mut tool = sim.stack_of("minecraft:diamond_axe");
        let p = sim.entities[i].block_pos();
        let special = sim.special_multiplier(p);
        sim.ench_from_provider(&mut tool, "minecraft:enderman_loot_drop", special, crate::enchant::Rng::Entity(i), p);
        let at = sim.entities[i].pos;
        let params = LootParams { tool: Some(tool), entity: true, this: Some(i), at: Some(at), ..LootParams::origin(p) };
        for st in sim.block_drops(carried, params) {
            sim.spawn_item(at, st, 10);
        }
    }

    /// `EnderMan.projectileReceivesSideEffectsOnHit`: an arrow that did not hurt it flies on.
    fn projectile_receives_side_effects_on_hit(&self, _sim: &Sim, _i: usize, was_hurt: bool) -> bool {
        was_hurt
    }

    /// `Enderman.requiresCustomPersistence`: it keeps a block it carries.
    fn requires_custom_persistence(&self, sim: &Sim, i: usize) -> bool {
        sim.enderman(i).is_some_and(|e| e.carried.is_some())
    }
}

/// Whether a thrown potion holds plain water.
fn is_water_potion(st: &Stack) -> bool {
    st.components.as_deref().is_some_and(|c| c.contains("\"minecraft:water\""))
}

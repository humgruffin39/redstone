//! Goals of tame animals: `SitWhenOrderedToGoal`, `FollowOwnerGoal`,
//! `LandOnOwnersShoulderGoal`, `BegGoal`, and the target goals `OwnerHurtByTargetGoal`,
//! `OwnerHurtTargetGoal`, `NonTameRandomTargetGoal`.

use super::{NearestAttackableTargetGoal, TargetGoal};
use crate::Sim;
use crate::goal_basics;
use crate::living::Slot;
use crate::mob::goal::{Flags, Goal};
use crate::mob::sensing::{EntityFilter, TargetSelector, Targeting};
use crate::mob::util::adjusted_tick_delay;
use crate::path::{PathType, path_type_static};
use rdk_core::Pos;

impl Sim {
    /// `TamableAnimal.unableToMoveToOwner`: ordered to sit, riding, leashed, or its owner is a
    /// spectator.
    pub fn tamable_unable_to_move_to_owner(&self, i: usize) -> bool {
        self.is_ordered_to_sit(i)
            || self.entities[i].vehicle.is_some()
            || self.mob(i).leash_holder.is_some()
            || self.mob_owner(i).is_some_and(|o| self.is_spectator(o))
    }

    /// `TamableAnimal.shouldTryTeleportToOwner`: 12 blocks or more from its owner.
    pub fn tamable_should_try_teleport_to_owner(&self, i: usize) -> bool {
        self.mob_owner(i).is_some_and(|o| self.dist_sqr_between(i, o) >= 144.0)
    }

    /// `TamableAnimal.tryToTeleportToOwner`: up to 10 tries at a spot 2 or 3 blocks from the
    /// owner's block, a block up or down.
    pub fn tamable_try_to_teleport_to_owner(&mut self, i: usize) {
        let Some(o) = self.mob_owner(i) else { return };
        let target = self.entities[o].block_pos();
        for _ in 0..10 {
            let r = &mut self.entities[i].random;
            // RANDOM: `this.random.nextIntBetweenInclusive(-3, 3)` for x, then for z.
            let xd = r.next_int_between(-3, 3);
            let zd = r.next_int_between(-3, 3);
            if xd.abs() >= 2 || zd.abs() >= 2 {
                // RANDOM: `this.random.nextIntBetweenInclusive(-1, 1)`.
                let yd = self.entities[i].random.next_int_between(-1, 1);
                if self.tamable_maybe_teleport_to(i, Pos::new(target.x + xd, target.y + yd, target.z + zd)) {
                    return;
                }
            }
        }
    }

    /// `maybeTeleportTo`.
    fn tamable_maybe_teleport_to(&mut self, i: usize, pos: Pos) -> bool {
        if !self.tamable_can_teleport_to(i, pos) {
            return false;
        }
        // `snapTo(x + 0.5, y, z + 0.5, yRot, xRot)`.
        let at = [pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5];
        self.set_entity_pos(i, at);
        self.entities[i].old_pos = at;
        let l = self.living_mut(i);
        l.y_rot_o = l.y_rot;
        l.x_rot_o = l.x_rot;
        self.mob_nav_stop(i);
        true
    }

    /// `canTeleportTo`: walkable, not onto leaves unless it flies, and room for it.
    fn tamable_can_teleport_to(&self, i: usize, pos: Pos) -> bool {
        if path_type_static(self, pos) != PathType::Walkable {
            return false;
        }
        let below = self.get(pos.below());
        if !self.mob_kind(i).can_fly_to_owner() && self.p.info(below).has_tag("minecraft:leaves") {
            return false;
        }
        let b = self.entities[i].block_pos();
        let (dx, dy, dz) = ((pos.x - b.x) as f64, (pos.y - b.y) as f64, (pos.z - b.z) as f64);
        let a = self.entities[i].aabb();
        let moved = [a[0] + dx, a[1] + dy, a[2] + dz, a[3] + dx, a[4] + dy, a[5] + dz];
        self.no_collision(&moved, &self.coll_ctx(i))
    }
}

/// `SitWhenOrderedToGoal`: a tame animal ordered to sit sits, on the ground out of water,
/// unless its owner near it was just hurt.
#[derive(Clone, Debug, Default)]
pub struct SitWhenOrderedToGoal;

impl SitWhenOrderedToGoal {
    pub fn new() -> SitWhenOrderedToGoal {
        SitWhenOrderedToGoal
    }
}

impl Goal for SitWhenOrderedToGoal {
    goal_basics!("SitWhenOrderedToGoal");

    fn flags(&self) -> Flags {
        Flags::JUMP | Flags::MOVE
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.is_ordered_to_sit(me)
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let ordered = sim.is_ordered_to_sit(me);
        if !ordered && !sim.is_tame(me) {
            return false;
        }
        if sim.is_in_water(me) || !sim.entities[me].on_ground {
            return false;
        }
        let Some(o) = sim.mob_owner(me) else { return true };
        if sim.dist_sqr_between(me, o) < 144.0 && sim.living(o).last_hurt_by_mob.is_some() {
            false
        } else {
            ordered
        }
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_nav_stop(me);
        sim.set_in_sitting_pose(me, true);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        sim.set_in_sitting_pose(me, false);
    }
}

/// `FollowOwnerGoal`: walks to its owner once further than `startDistance`, until within
/// `stopDistance`, wading through water on the way, and teleports to it when 12 blocks away.
#[derive(Clone, Debug)]
pub struct FollowOwnerGoal {
    owner: Option<u64>,
    pub speed_modifier: f64,
    time_to_recalc_path: i32,
    pub stop_distance: f32,
    pub start_distance: f32,
    old_water_cost: f32,
}

impl FollowOwnerGoal {
    /// `new FollowOwnerGoal(tamable, speedModifier, startDistance, stopDistance)`; the game
    /// refuses mobs without a ground or flying navigation.
    pub fn new(speed_modifier: f64, start_distance: f32, stop_distance: f32) -> FollowOwnerGoal {
        FollowOwnerGoal {
            owner: None,
            speed_modifier,
            time_to_recalc_path: 0,
            stop_distance,
            start_distance,
            old_water_cost: 0.0,
        }
    }
}

impl Goal for FollowOwnerGoal {
    goal_basics!("FollowOwnerGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(o) = sim.mob_owner(me) else { return false };
        if sim.tamable_unable_to_move_to_owner(me) {
            return false;
        }
        if sim.dist_sqr_between(me, o) < (self.start_distance * self.start_distance) as f64 {
            return false;
        }
        self.owner = Some(sim.entities[o].uid);
        true
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if sim.mob_nav_done(me) || sim.tamable_unable_to_move_to_owner(me) {
            return false;
        }
        let Some(o) = self.owner.and_then(|u| sim.index_of(u)) else { return false };
        !(sim.dist_sqr_between(me, o) <= (self.stop_distance * self.stop_distance) as f64)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.time_to_recalc_path = 0;
        let m = sim.mob_mut(me);
        self.old_water_cost = m.malus[PathType::Water as usize].unwrap_or(PathType::Water.malus());
        m.set_malus(PathType::Water, 0.0);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.owner = None;
        sim.mob_nav_stop(me);
        sim.mob_mut(me).set_malus(PathType::Water, self.old_water_cost);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let far = sim.tamable_should_try_teleport_to_owner(me);
        let owner = self.owner.and_then(|u| sim.index_of(u));
        if !far && let Some(o) = owner {
            let x = sim.mob_kind(me).max_head_x_rot(sim, me);
            sim.mob_look_at_entity_with(me, o, 10.0, x);
        }
        self.time_to_recalc_path -= 1;
        if self.time_to_recalc_path <= 0 {
            self.time_to_recalc_path = adjusted_tick_delay(false, 10);
            if far {
                sim.tamable_try_to_teleport_to_owner(me);
            } else if let Some(o) = owner {
                sim.mob_move_to_entity(me, o, self.speed_modifier);
            }
        }
    }
}

/// `LandOnOwnersShoulderGoal`: a parrot that may sit on a shoulder lands on its owner's when it
/// touches them, and then cannot be interrupted.
#[derive(Clone, Debug, Default)]
pub struct LandOnOwnersShoulderGoal {
    is_sitting_on_shoulder: bool,
}

impl LandOnOwnersShoulderGoal {
    pub fn new() -> LandOnOwnersShoulderGoal {
        LandOnOwnersShoulderGoal::default()
    }
}

impl Goal for LandOnOwnersShoulderGoal {
    goal_basics!("LandOnOwnersShoulderGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(o) = sim.mob_owner(me).filter(|&o| sim.is_player(o)) else { return false };
        // Players do not fly in the simulator.
        let can_be_sat_on = !sim.is_spectator(o) && !sim.is_in_water(o) && !sim.living(o).in_powder_snow;
        !sim.is_ordered_to_sit(me) && can_be_sat_on && sim.mob_kind(me).can_sit_on_shoulder(sim, me)
    }

    fn is_interruptable(&self) -> bool {
        !self.is_sitting_on_shoulder
    }

    fn start(&mut self, _sim: &mut Sim, _me: usize) {
        self.is_sitting_on_shoulder = false;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        if self.is_sitting_on_shoulder || sim.mob(me).sitting || sim.mob(me).leash_holder.is_some() {
            return;
        }
        let Some(o) = sim.mob_owner(me).filter(|&o| sim.is_player(o)) else { return };
        if crate::entity::intersects(&sim.entities[me].aabb(), &sim.entities[o].aabb()) {
            let kind = sim.mob_kind(me);
            self.is_sitting_on_shoulder = kind.set_entity_on_shoulder(sim, me, o);
        }
    }
}

/// `BegGoal`: a wolf looks, interested, at the nearest player within reach holding a bone or
/// its food.
#[derive(Clone, Debug)]
pub struct BegGoal {
    player: Option<u64>,
    pub look_distance: f32,
    look_time: i32,
}

impl BegGoal {
    /// `new BegGoal(wolf, lookDistance)`.
    pub fn new(look_distance: f32) -> BegGoal {
        BegGoal { player: None, look_distance, look_time: 0 }
    }

    /// `playerHoldingInteresting`.
    fn holding_interesting(sim: &Sim, me: usize, p: usize) -> bool {
        [Slot::MainHand, Slot::OffHand].into_iter().any(|h| {
            sim.living(p).item(h).is_some_and(|s| s.item == "minecraft:bone" || sim.animal_is_food(me, s))
        })
    }
}

impl Goal for BegGoal {
    goal_basics!("BegGoal");

    fn flags(&self) -> Flags {
        Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let t = Targeting::non_combat().range(self.look_distance as f64);
        let at = sim.entities[me].pos;
        let p = sim.nearest_player_targeted(&t, Some(me), at);
        self.player = p.map(|p| sim.entities[p].uid);
        p.is_some_and(|p| BegGoal::holding_interesting(sim, me, p))
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(p) = self.player.and_then(|u| sim.index_of(u)) else { return false };
        if !sim.is_alive(p) {
            return false;
        }
        if sim.dist_sqr_between(me, p) > (self.look_distance * self.look_distance) as f64 {
            return false;
        }
        self.look_time > 0 && BegGoal::holding_interesting(sim, me, p)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let kind = sim.mob_kind(me);
        kind.set_interested(sim, me, true);
        // RANDOM: `this.adjustedTickDelay(40 + this.wolf.getRandom().nextInt(40))`.
        let t = 40 + sim.entities[me].random.next_int(40);
        self.look_time = adjusted_tick_delay(false, t);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        let kind = sim.mob_kind(me);
        kind.set_interested(sim, me, false);
        self.player = None;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        if let Some(p) = self.player.and_then(|u| sim.index_of(u)) {
            let at = [sim.entities[p].pos[0], sim.eye_y(p), sim.entities[p].pos[2]];
            let x = sim.mob_kind(me).max_head_x_rot(sim, me);
            sim.mob_mut(me).look.set_look_at(at, 10.0, x);
        }
        self.look_time -= 1;
    }
}

/// `OwnerHurtByTargetGoal`: a tame animal not sitting targets whoever last hurt its owner
/// (within 100 ticks, not by damage in `#no_wolf_retaliation`), once per hurt.
#[derive(Clone, Debug)]
pub struct OwnerHurtByTargetGoal {
    pub base: TargetGoal,
    owner_last_hurt_by: Option<u64>,
    timestamp: u32,
}

impl OwnerHurtByTargetGoal {
    pub fn new() -> OwnerHurtByTargetGoal {
        OwnerHurtByTargetGoal { base: TargetGoal::new(false, false), owner_last_hurt_by: None, timestamp: 0 }
    }
}

impl Default for OwnerHurtByTargetGoal {
    fn default() -> Self {
        OwnerHurtByTargetGoal::new()
    }
}

impl Goal for OwnerHurtByTargetGoal {
    goal_basics!("OwnerHurtByTargetGoal");

    fn flags(&self) -> Flags {
        Flags::TARGET
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if !sim.is_tame(me) || sim.is_ordered_to_sit(me) {
            return false;
        }
        let Some(o) = sim.mob_owner(me) else { return false };
        // `owner.getLastDamageSource(100)`.
        let source = sim.living(o).last_damage.as_ref().filter(|(_, at)| sim.time.saturating_sub(*at) <= 100);
        let Some((kind, _)) = source else { return false };
        if crate::living::damage_in_tag(kind, "minecraft:no_wolf_retaliation") {
            return false;
        }
        self.owner_last_hurt_by = sim.living(o).last_hurt_by_mob;
        let ts = sim.living(o).last_hurt_by_mob_time;
        let hurt_by = self.owner_last_hurt_by.and_then(|u| sim.index_of(u));
        ts != self.timestamp
            && self.base.can_attack(sim, me, hurt_by, &Targeting::combat())
            && hurt_by.is_some_and(|h| sim.mob_kind(me).wants_to_attack(sim, me, h, o))
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let t = self.owner_last_hurt_by.and_then(|u| sim.index_of(u));
        sim.mob_set_target(me, t);
        if let Some(o) = sim.mob_owner(me) {
            self.timestamp = sim.living(o).last_hurt_by_mob_time;
        }
        self.base.start();
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }
}

/// `LivingEntity.getLastHurtMob` and `getLastHurtMobTimestamp`: only mobs hit anything in the
/// simulator, so a player's are always nothing and 0.
fn last_hurt_mob(sim: &Sim, j: usize) -> (Option<u64>, u32) {
    if sim.is_mob(j) {
        let m = sim.mob(j);
        // `baseTick` forgets a dead `lastHurtMob`.
        (m.last_hurt_mob.filter(|u| sim.index_of(*u).is_some_and(|k| sim.is_alive(k))), m.last_hurt_mob_timestamp)
    } else {
        (None, 0)
    }
}

/// `OwnerHurtTargetGoal`: a tame animal not sitting targets whatever its owner last hit, once
/// per hit.
#[derive(Clone, Debug)]
pub struct OwnerHurtTargetGoal {
    pub base: TargetGoal,
    owner_last_hurt: Option<u64>,
    timestamp: u32,
}

impl OwnerHurtTargetGoal {
    pub fn new() -> OwnerHurtTargetGoal {
        OwnerHurtTargetGoal { base: TargetGoal::new(false, false), owner_last_hurt: None, timestamp: 0 }
    }
}

impl Default for OwnerHurtTargetGoal {
    fn default() -> Self {
        OwnerHurtTargetGoal::new()
    }
}

impl Goal for OwnerHurtTargetGoal {
    goal_basics!("OwnerHurtTargetGoal");

    fn flags(&self) -> Flags {
        Flags::TARGET
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if !sim.is_tame(me) || sim.is_ordered_to_sit(me) {
            return false;
        }
        let Some(o) = sim.mob_owner(me) else { return false };
        let (hurt, ts) = last_hurt_mob(sim, o);
        self.owner_last_hurt = hurt;
        let hurt = hurt.and_then(|u| sim.index_of(u));
        ts != self.timestamp
            && self.base.can_attack(sim, me, hurt, &Targeting::combat())
            && hurt.is_some_and(|h| sim.mob_kind(me).wants_to_attack(sim, me, h, o))
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let t = self.owner_last_hurt.and_then(|u| sim.index_of(u));
        sim.mob_set_target(me, t);
        if let Some(o) = sim.mob_owner(me) {
            self.timestamp = last_hurt_mob(sim, o).1;
        }
        self.base.start();
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }
}

/// `NonTameRandomTargetGoal`: a [`NearestAttackableTargetGoal`] (interval 10, need not reach)
/// for an animal that is not tame, which keeps its target only while the conditions hold.
#[derive(Clone, Debug)]
pub struct NonTameRandomTargetGoal {
    pub base: NearestAttackableTargetGoal,
}

impl NonTameRandomTargetGoal {
    /// `new NonTameRandomTargetGoal(mob, targetType, mustSee, selector)`.
    pub fn new(target_type: EntityFilter, must_see: bool, selector: Option<TargetSelector>) -> NonTameRandomTargetGoal {
        NonTameRandomTargetGoal { base: NearestAttackableTargetGoal::with(target_type, 10, must_see, false, selector) }
    }
}

impl Goal for NonTameRandomTargetGoal {
    goal_basics!("NonTameRandomTargetGoal");

    fn flags(&self) -> Flags {
        Flags::TARGET
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        !sim.is_tame(me) && self.base.can_use(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        // `targetConditions.test(level, mob, target)`, the conditions as made: combat, within
        // the follow range when the goal was made, taken as the follow range now.
        let Some(t) = self.base.target.and_then(|u| sim.index_of(u)) else { return false };
        let c = self.base.conditions(sim, me);
        sim.targeting_test(&c, Some(me), t)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }
}

//! Goals of following others: `FollowMobGoal`, `FollowFlockLeaderGoal` (with the
//! `AbstractSchoolingFish` methods it calls), `FollowPlayerRiddenEntityGoal`,
//! `LlamaFollowCaravanGoal`.

use crate::Sim;
use crate::goal_basics;
use crate::mob::goal::{Flags, Goal};
use crate::mob::sensing::inflate;
use crate::mob::util::{adjusted_tick_delay, reduced_tick_delay};
use crate::path::PathType;
use rdk_core::Pos;

/// `FollowMobGoal`: follows the first visible mob of another class within `areaSize`, keeping
/// `stopDistance` off, wading through water.
#[derive(Clone, Debug)]
pub struct FollowMobGoal {
    following_mob: Option<u64>,
    pub speed_modifier: f64,
    time_to_recalc_path: i32,
    pub stop_distance: f32,
    old_water_cost: f32,
    pub area_size: f32,
}

impl FollowMobGoal {
    /// `new FollowMobGoal(mob, speedModifier, stopDistance, areaSize)`; the game refuses mobs
    /// without a ground or flying navigation.
    pub fn new(speed_modifier: f64, stop_distance: f32, area_size: f32) -> FollowMobGoal {
        FollowMobGoal {
            following_mob: None,
            speed_modifier,
            time_to_recalc_path: 0,
            stop_distance,
            old_water_cost: 0.0,
            area_size,
        }
    }
}

impl Goal for FollowMobGoal {
    goal_basics!("FollowMobGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let a = self.area_size as f64;
        let area = inflate(&sim.entities[me].aabb(), a, a, a);
        let mobs = sim.living_in(&area, crate::mob::sensing::EntityFilter::Living);
        // `getEntitiesOfClass(Mob.class, box, input -> mob.getClass() != input.getClass())`.
        let found = mobs.into_iter().find(|&j| sim.is_mob(j) && !sim.same_class(me, j) && !sim.living(j).has_effect("minecraft:invisibility"));
        self.following_mob = found.map(|j| sim.entities[j].uid);
        found.is_some()
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(j) = self.following_mob.and_then(|u| sim.index_of(u)) else { return false };
        !sim.mob_nav_done(me) && sim.dist_sqr_between(me, j) > (self.stop_distance * self.stop_distance) as f64
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.time_to_recalc_path = 0;
        let m = sim.mob_mut(me);
        self.old_water_cost = m.malus[PathType::Water as usize].unwrap_or(PathType::Water.malus());
        m.set_malus(PathType::Water, 0.0);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.following_mob = None;
        sim.mob_nav_stop(me);
        sim.mob_mut(me).set_malus(PathType::Water, self.old_water_cost);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(j) = self.following_mob.and_then(|u| sim.index_of(u)) else { return };
        if sim.mob(me).leash_holder.is_some() {
            return;
        }
        let x = sim.mob_kind(me).max_head_x_rot(sim, me);
        sim.mob_look_at_entity_with(me, j, 10.0, x);
        self.time_to_recalc_path -= 1;
        if self.time_to_recalc_path > 0 {
            return;
        }
        self.time_to_recalc_path = adjusted_tick_delay(false, 10);
        let (p, q) = (sim.entities[me].pos, sim.entities[j].pos);
        let d = [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
        let dist_sqr = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
        let stop = self.stop_distance as f64;
        if !(dist_sqr <= (self.stop_distance * self.stop_distance) as f64) {
            sim.mob_move_to_entity(me, j, self.speed_modifier);
        } else {
            sim.mob_nav_stop(me);
            // The followed mob's look control wanting to look at this mob's feet.
            let looks_here = sim.is_mob(j) && {
                let l = &sim.mob(j).look;
                l.wanted == p
            };
            if dist_sqr <= stop || looks_here {
                let (dx, dz) = (q[0] - p[0], q[2] - p[2]);
                sim.mob_move_to(me, [p[0] - dx, p[1], p[2] - dz], self.speed_modifier);
            }
        }
    }
}

impl Sim {
    /// `AbstractSchoolingFish.isFollower`: it has a living leader.
    pub fn fish_is_follower(&self, i: usize) -> bool {
        self.mob(i).school_leader.and_then(|u| self.index_of(u)).is_some_and(|l| self.is_alive(l))
    }

    /// `hasFollowers`.
    pub fn fish_has_followers(&self, i: usize) -> bool {
        self.mob(i).school_size > 1
    }

    /// `canBeFollowed`: has followers, with room for more.
    pub fn fish_can_be_followed(&self, i: usize) -> bool {
        self.fish_has_followers(i) && self.mob(i).school_size < self.mob_kind(i).max_school_size()
    }

    /// `startFollowing`.
    pub fn fish_start_following(&mut self, i: usize, leader: usize) {
        self.mob_mut(i).school_leader = Some(self.entities[leader].uid);
        self.mob_mut(leader).school_size += 1;
    }

    /// `stopFollowing`.
    pub fn fish_stop_following(&mut self, i: usize) {
        if let Some(l) = self.mob(i).school_leader.and_then(|u| self.index_of(u)) {
            self.mob_mut(l).school_size -= 1;
        }
        self.mob_mut(i).school_leader = None;
    }
}

/// `FollowFlockLeaderGoal`: a schooling fish without followers follows its leader, and now and
/// then forms a school with the fish of its class within 8.
#[derive(Clone, Debug)]
pub struct FollowFlockLeaderGoal {
    time_to_recalc_path: i32,
    next_start_tick: i32,
}

impl FollowFlockLeaderGoal {
    /// `new FollowFlockLeaderGoal(mob)`, which draws its first wait.
    pub fn new(sim: &mut Sim, i: usize) -> FollowFlockLeaderGoal {
        FollowFlockLeaderGoal { time_to_recalc_path: 0, next_start_tick: FollowFlockLeaderGoal::next_start_tick(sim, i) }
    }

    /// `nextStartTick`.
    fn next_start_tick(sim: &mut Sim, i: usize) -> i32 {
        // RANDOM: `reducedTickDelay(200 + mob.getRandom().nextInt(200) % 20)`.
        reduced_tick_delay(200 + sim.entities[i].random.next_int(200) % 20)
    }
}

impl Goal for FollowFlockLeaderGoal {
    goal_basics!("FollowFlockLeaderGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if sim.fish_has_followers(me) {
            return false;
        }
        if sim.fish_is_follower(me) {
            return true;
        }
        if self.next_start_tick > 0 {
            self.next_start_tick -= 1;
            return false;
        }
        self.next_start_tick = FollowFlockLeaderGoal::next_start_tick(sim, me);
        let area = inflate(&sim.entities[me].aabb(), 8.0, 8.0, 8.0);
        let mut fish = sim.living_in(&area, crate::mob::sensing::EntityFilter::Living);
        fish.retain(|&j| {
            sim.is_mob(j) && sim.same_class(me, j) && (sim.fish_can_be_followed(j) || !sim.fish_is_follower(j))
        });
        // `findAny` of a sequential stream is the first.
        let leader = fish.iter().copied().find(|&j| sim.fish_can_be_followed(j)).unwrap_or(me);
        // `addFollowers`: those not following, the first `max - schoolSize` of them, but itself.
        let limit = (sim.mob_kind(leader).max_school_size() - sim.mob(leader).school_size).max(0) as usize;
        let mut taken = 0;
        for f in fish {
            if taken >= limit {
                break;
            }
            if sim.fish_is_follower(f) {
                continue;
            }
            taken += 1;
            if f != leader {
                sim.fish_start_following(f, leader);
            }
        }
        sim.fish_is_follower(me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        // `inRangeOfLeader`.
        let leader = sim.mob(me).school_leader.and_then(|u| sim.index_of(u));
        sim.fish_is_follower(me) && leader.is_some_and(|l| sim.dist_sqr_between(me, l) <= 121.0)
    }

    fn start(&mut self, _sim: &mut Sim, _me: usize) {
        self.time_to_recalc_path = 0;
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        sim.fish_stop_following(me);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.time_to_recalc_path -= 1;
        if self.time_to_recalc_path <= 0 {
            self.time_to_recalc_path = adjusted_tick_delay(false, 10);
            // `pathToLeader`.
            if sim.fish_is_follower(me)
                && let Some(l) = sim.mob(me).school_leader.and_then(|u| sim.index_of(u))
            {
                sim.mob_move_to_entity(me, l, 1.0);
            }
        }
    }
}

/// `Player.hasMovedHorizontallyRecently`: players do not move on their own in the simulator.
fn moved_horizontally_recently(_sim: &Sim, _player: usize) -> bool {
    false
}

/// `FollowPlayerRiddenEntityGoal`: a dolphin swims behind, then ahead of, a boat (or other
/// vehicle of a class) a moving player steers within 5 blocks.
#[derive(Clone, Debug)]
pub struct FollowPlayerRiddenEntityGoal {
    time_to_recalc_path: i32,
    /// `entityTypeToFollow`, by entity type.
    pub entity_type_to_follow: fn(&Sim, usize) -> bool,
    following: Option<u64>,
    /// `GO_IN_ENTITY_DIRECTION` rather than `GO_TO_ENTITY`.
    ahead: bool,
}

impl FollowPlayerRiddenEntityGoal {
    /// `new FollowPlayerRiddenEntityGoal(mob, entityTypeToFollow)`.
    pub fn new(entity_type_to_follow: fn(&Sim, usize) -> bool) -> FollowPlayerRiddenEntityGoal {
        FollowPlayerRiddenEntityGoal { time_to_recalc_path: 0, entity_type_to_follow, following: None, ahead: false }
    }

    /// The entities of the class within 5, and the player steering each.
    fn ridden_near(&self, sim: &Sim, me: usize) -> Vec<Option<usize>> {
        let area = inflate(&sim.entities[me].aabb(), 5.0, 5.0, 5.0);
        let test = self.entity_type_to_follow;
        sim.entities_in(&area, |_| true)
            .into_iter()
            .filter(|&j| test(sim, j))
            .map(|j| sim.entities[j].passengers.first().and_then(|u| sim.index_of(*u)).filter(|&p| sim.is_player(p)))
            .collect()
    }
}

impl Goal for FollowPlayerRiddenEntityGoal {
    goal_basics!("FollowPlayerRiddenEntityGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if self.following.and_then(|u| sim.index_of(u)).is_some_and(|p| moved_horizontally_recently(sim, p)) {
            return true;
        }
        self.ridden_near(sim, me).into_iter().flatten().any(|p| moved_horizontally_recently(sim, p))
    }

    fn is_interruptable(&self) -> bool {
        true
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, _me: usize) -> bool {
        let Some(p) = self.following.and_then(|u| sim.index_of(u)) else { return false };
        sim.entities[p].vehicle.is_some() && moved_horizontally_recently(sim, p)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        if let Some(p) = self.ridden_near(sim, me).into_iter().flatten().next() {
            self.following = Some(sim.entities[p].uid);
        }
        self.time_to_recalc_path = 0;
        self.ahead = false;
    }

    fn stop(&mut self, _sim: &mut Sim, _me: usize) {
        self.following = None;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let speed = if self.ahead { 0.01 } else { 0.015 };
        let l = sim.living(me);
        let input = [l.xxa as f64, l.yya as f64, l.zza as f64];
        sim.move_relative(me, speed, input);
        let v = sim.entities[me].vel;
        sim.entity_move(me, v);
        self.time_to_recalc_path -= 1;
        if self.time_to_recalc_path > 0 {
            return;
        }
        self.time_to_recalc_path = adjusted_tick_delay(false, 10);
        let Some(p) = self.following.and_then(|u| sim.index_of(u)) else { return };
        let pb = sim.entities[p].block_pos();
        let (sx, sz) = super::water::motion_step(sim.living(p).y_rot);
        if !self.ahead {
            // Behind it, a block down: `relative(getDirection().getOpposite())`.
            let behind = Pos::new(pb.x - sx, pb.y - 1, pb.z - sz);
            sim.mob_move_to(me, [behind.x as f64, behind.y as f64, behind.z as f64], 1.0);
            if (sim.dist_sqr_between(me, p).sqrt() as f32) < 4.0 {
                self.time_to_recalc_path = 0;
                self.ahead = true;
            }
        } else {
            let go = Pos::new(pb.x + sx * 10, pb.y, pb.z + sz * 10);
            sim.mob_move_to(me, [go.x as f64, (go.y - 1) as f64, go.z as f64], 1.0);
            if (sim.dist_sqr_between(me, p).sqrt() as f32) > 12.0 {
                self.time_to_recalc_path = 0;
                self.ahead = false;
            }
        }
    }
}

impl Sim {
    /// `Llama.inCaravan`.
    pub fn llama_in_caravan(&self, i: usize) -> bool {
        self.mob(i).caravan_head.is_some()
    }

    /// `Llama.getCaravanHead`.
    pub fn llama_caravan_head(&self, i: usize) -> Option<usize> {
        self.mob(i).caravan_head.and_then(|u| self.index_of(u))
    }

    /// `Llama.joinCaravan(head)`.
    pub fn llama_join_caravan(&mut self, i: usize, head: usize) {
        self.mob_mut(i).caravan_head = Some(self.entities[head].uid);
        self.mob_mut(head).caravan_tail = Some(self.entities[i].uid);
    }

    /// `Llama.leaveCaravan`.
    pub fn llama_leave_caravan(&mut self, i: usize) {
        if let Some(h) = self.llama_caravan_head(i) {
            self.mob_mut(h).caravan_tail = None;
        }
        self.mob_mut(i).caravan_head = None;
    }
}

/// `LlamaFollowCaravanGoal`: a llama joins the end of the nearest caravan (or a leashed llama)
/// within reach that leads to a leashed llama, and walks 2 blocks behind the one ahead.
#[derive(Clone, Debug)]
pub struct LlamaFollowCaravanGoal {
    pub speed_modifier: f64,
    dist_check_counter: i32,
}

impl LlamaFollowCaravanGoal {
    /// `new LlamaFollowCaravanGoal(llama, speedModifier)`.
    pub fn new(speed_modifier: f64) -> LlamaFollowCaravanGoal {
        LlamaFollowCaravanGoal { speed_modifier, dist_check_counter: 0 }
    }

    /// `firstIsLeashed`: the caravan leads to a leashed llama within 8.
    fn first_is_leashed(sim: &Sim, current: usize, counter: i32) -> bool {
        if counter > 8 || !sim.llama_in_caravan(current) {
            return false;
        }
        let Some(h) = sim.llama_caravan_head(current) else { return false };
        if sim.mob(h).leash_holder.is_some() { true } else { LlamaFollowCaravanGoal::first_is_leashed(sim, h, counter + 1) }
    }
}

impl Goal for LlamaFollowCaravanGoal {
    goal_basics!("LlamaFollowCaravanGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if sim.mob(me).leash_holder.is_some() || sim.llama_in_caravan(me) {
            return false;
        }
        let area = inflate(&sim.entities[me].aabb(), 9.0, 4.0, 9.0);
        let llamas: Vec<usize> = sim
            .entities_in(&area, |_| true)
            .into_iter()
            .filter(|&j| {
                j != me && sim.is_mob(j) && {
                    let id = sim.entity_type_id(j);
                    id == "minecraft:llama" || id == "minecraft:trader_llama"
                }
            })
            .collect();
        let mut closest = None;
        let mut closest_dist = f64::MAX;
        for &j in &llamas {
            if sim.llama_in_caravan(j) && sim.mob(j).caravan_tail.is_none() {
                let d = sim.dist_sqr_between(me, j);
                if !(d > closest_dist) {
                    closest_dist = d;
                    closest = Some(j);
                }
            }
        }
        if closest.is_none() {
            for &j in &llamas {
                if sim.mob(j).leash_holder.is_some() && sim.mob(j).caravan_tail.is_none() {
                    let d = sim.dist_sqr_between(me, j);
                    if !(d > closest_dist) {
                        closest_dist = d;
                        closest = Some(j);
                    }
                }
            }
        }
        let Some(c) = closest else { return false };
        if closest_dist < 4.0 {
            return false;
        }
        if sim.mob(c).leash_holder.is_none() && !LlamaFollowCaravanGoal::first_is_leashed(sim, c, 1) {
            return false;
        }
        sim.llama_join_caravan(me, c);
        true
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(h) = sim.llama_caravan_head(me) else { return false };
        if !sim.is_alive(h) || !LlamaFollowCaravanGoal::first_is_leashed(sim, me, 0) {
            return false;
        }
        if sim.dist_sqr_between(me, h) > 676.0 {
            if self.speed_modifier <= 3.0 {
                self.speed_modifier *= 1.2;
                self.dist_check_counter = reduced_tick_delay(40);
                return true;
            }
            if self.dist_check_counter == 0 {
                return false;
            }
        }
        if self.dist_check_counter > 0 {
            self.dist_check_counter -= 1;
        }
        true
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        sim.llama_leave_caravan(me);
        self.speed_modifier = 2.1;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(h) = sim.llama_caravan_head(me) else { return };
        let on_knot = sim
            .mob(me)
            .leash_holder
            .and_then(|u| sim.index_of(u))
            .is_some_and(|k| sim.entity_type_id(k) == "minecraft:leash_knot");
        if on_knot {
            return;
        }
        let (p, q) = (sim.entities[me].pos, sim.entities[h].pos);
        let distance = sim.dist_sqr_between(me, h).sqrt() as f32 as f64;
        let d = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let n = if len < 1.0e-5 { [0.0; 3] } else { [d[0] / len, d[1] / len, d[2] / len] };
        let s = (distance - 2.0).max(0.0);
        sim.mob_move_to(me, [p[0] + n[0] * s, p[1] + n[1] * s, p[2] + n[2] * s], self.speed_modifier);
    }
}

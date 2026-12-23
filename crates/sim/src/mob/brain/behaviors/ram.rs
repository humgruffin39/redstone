//! Ramming (goats): `PrepareRamNearestTarget`, which walks to a spot in line with the nearest
//! target and waits there, and `RamTarget`, which charges, hurts and knocks back what it meets,
//! or snaps a horn on a block that breaks horns.

use super::jump::mob_malus;
use crate::Sim;
use crate::living::DamageSource;
use crate::mob::brain::behavior::{Behavior, BehaviorControl, Task};
use crate::mob::brain::memory::{Memory, MemoryStatus, MemoryValue, PositionTracker, WalkTarget};
use crate::mob::sensing::{EntityFilter, Targeting};
use crate::path::{containing, path_type_static};
use rdk_core::Pos;

/// What a rammer does beside the behaviors: its time between rams (`getTimeBetweenRams`), the
/// knockback (`getKnockbackForce`), and dropping a horn (`Goat.dropHorn`).
#[derive(Clone, Copy, Debug)]
pub struct Rammer {
    pub time_between_rams: fn(&Sim, usize) -> (i32, i32),
    pub knockback_force: fn(&Sim, usize) -> f64,
    pub drop_horn: fn(&mut Sim, usize) -> bool,
}

impl Sim {
    /// `PrepareRamNearestTarget.isWalkableBlock`: a stable destination with no malus.
    fn ram_walkable(&self, me: usize, pos: Pos) -> bool {
        let pm = self.path_mob(me);
        let stable = self.mob(me).nav.as_ref().is_some_and(|n| n.is_stable_destination(self, &pm, pos));
        stable && mob_malus(self, me, path_type_static(self, pos)) == 0.0
    }
}

/// `PrepareRamNearestTarget.RamCandidate`.
#[derive(Clone, Copy, Debug)]
struct RamCandidate {
    start: Pos,
    target_pos: Pos,
    target: u64,
}

/// `PrepareRamNearestTarget`.
#[derive(Clone, Debug)]
pub struct PrepareRamNearestTarget {
    cooldown_on_fail: fn(&Sim, usize) -> i32,
    min_ram_distance: i32,
    max_ram_distance: i32,
    walk_speed: f32,
    targeting: Targeting,
    ram_prepare_time: i64,
    reached_ram_position_timestamp: Option<i64>,
    ram_candidate: Option<RamCandidate>,
}

/// `new PrepareRamNearestTarget(getCooldownOnFail, minRamDistance, maxRamDistance, walkSpeed,
/// ramTargeting, ramPrepareTime, getPrepareRamSound)`.
pub fn prepare_ram_nearest_target(
    cooldown_on_fail: fn(&Sim, usize) -> i32,
    min_ram_distance: i32,
    max_ram_distance: i32,
    walk_speed: f32,
    targeting: Targeting,
    ram_prepare_time: i64,
) -> Box<dyn BehaviorControl> {
    let entry = vec![
        (Memory::LookTarget, MemoryStatus::Registered),
        (Memory::RamCooldownTicks, MemoryStatus::ValueAbsent),
        (Memory::NearestVisibleLivingEntities, MemoryStatus::ValuePresent),
        (Memory::RamTarget, MemoryStatus::ValueAbsent),
    ];
    let t = PrepareRamNearestTarget {
        cooldown_on_fail,
        min_ram_distance,
        max_ram_distance,
        walk_speed,
        targeting,
        ram_prepare_time,
        reached_ram_position_timestamp: None,
        ram_candidate: None,
    };
    Behavior::new(t, entry, 160, 160).boxed()
}

impl PrepareRamNearestTarget {
    /// `calculateRammingStartPosition`: from the target's block, as far as the ground stays
    /// walkable in each direction (up to the maximum), far enough away; the nearest it can reach.
    fn ramming_start(&self, sim: &mut Sim, me: usize, target: usize) -> Option<Pos> {
        let target_pos = sim.entities[target].block_pos();
        if !sim.ram_walkable(me, target_pos) {
            return None;
        }
        let mut possible = Vec::new();
        for d in rdk_core::Dir::HORIZONTAL {
            let mut p = target_pos;
            for _ in 0..self.max_ram_distance {
                p = p.offset(d);
                if !sim.ram_walkable(me, p) {
                    p = p.offset(d.opposite());
                    break;
                }
            }
            let manhattan = (p.x - target_pos.x).abs() + (p.y - target_pos.y).abs() + (p.z - target_pos.z).abs();
            if manhattan >= self.min_ram_distance {
                possible.push(p);
            }
        }
        // A stable sort by the squared distance from where it stands.
        let here = sim.entities[me].block_pos();
        let dist = |p: &Pos| {
            let (dx, dy, dz) = ((p.x - here.x) as f64, (p.y - here.y) as f64, (p.z - here.z) as f64);
            dx * dx + dy * dy + dz * dz
        };
        possible.sort_by(|a, b| dist(a).total_cmp(&dist(b)));
        possible.into_iter().find(|&p| {
            let at = [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5];
            sim.mob_create_path_at(me, at, 0).is_some_and(|path| path.can_reach())
        })
    }

    /// `chooseRamPosition`.
    fn choose_ram_position(&mut self, sim: &mut Sim, me: usize, target: usize) {
        self.reached_ram_position_timestamp = None;
        let target_pos = sim.entities[target].block_pos();
        let uid = sim.entities[target].uid;
        self.ram_candidate =
            self.ramming_start(sim, me, target).map(|start| RamCandidate { start, target_pos, target: uid });
    }
}

/// `getEdgeOfBlock`: the bottom center of the target's block, half a block back toward the start.
fn edge_of_block(start: Pos, target: Pos) -> [f64; 3] {
    let sign = |v: i32| v.signum() as f64;
    let x = 0.5 * sign(target.x - start.x);
    let z = 0.5 * sign(target.z - start.z);
    [target.x as f64 + 0.5 + x, target.y as f64, target.z as f64 + 0.5 + z]
}

impl Task for PrepareRamNearestTarget {
    fn name(&self) -> &'static str {
        "PrepareRamNearestTarget"
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let targeting = self.targeting;
        if let Some(t) = sim.visible_find_closest(me, |s, j| s.targeting_test(&targeting, Some(me), j)) {
            self.choose_ram_position(sim, me, t);
        }
    }

    fn can_still_use(&mut self, sim: &mut Sim, _me: usize, _time: i64) -> bool {
        self.ram_candidate.is_some_and(|c| sim.index_of(c.target).is_some_and(|j| sim.is_alive(j)))
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, time: i64) {
        let Some(c) = self.ram_candidate else { return };
        let Some(t) = sim.index_of(c.target) else { return };
        let walk = WalkTarget { target: PositionTracker::block(c.start), speed: self.walk_speed, close_enough: 0 };
        let b = sim.brain_mut(me);
        b.set(Memory::WalkTarget, MemoryValue::Walk(walk));
        b.set(Memory::LookTarget, MemoryValue::Look(PositionTracker::entity(c.target, true)));
        if sim.entities[t].block_pos() != c.target_pos {
            // `broadcastEntityEvent(58/59)` only moves the head on clients.
            sim.mob_nav_stop(me);
            self.choose_ram_position(sim, me, t);
            return;
        }
        if sim.entities[me].block_pos() == c.start {
            let since = *self.reached_ram_position_timestamp.get_or_insert(time);
            if time - since >= self.ram_prepare_time {
                let at = edge_of_block(c.start, c.target_pos);
                sim.brain_mut(me).set(Memory::RamTarget, MemoryValue::Vec3(at));
                // `playSound(..., body.getVoicePitch())`.
                sim.voice_pitch(me);
                self.ram_candidate = None;
            }
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if !sim.brain(me).has_memory(Memory::RamTarget) {
            let cooldown = (self.cooldown_on_fail)(sim, me);
            sim.brain_mut(me).set(Memory::RamCooldownTicks, MemoryValue::Int(cooldown));
        }
    }
}

/// `RamTarget`.
#[derive(Clone, Debug)]
pub struct RamTarget {
    rammer: Rammer,
    targeting: Targeting,
    speed: f32,
    ram_direction: [f64; 3],
}

/// `new RamTarget(getTimeBetweenRams, ramTargeting, speed, getKnockbackForce, getImpactSound,
/// getHornBreakSound)`: the sounds draw nothing.
pub fn ram_target(rammer: Rammer, targeting: Targeting, speed: f32) -> Box<dyn BehaviorControl> {
    let entry =
        vec![(Memory::RamCooldownTicks, MemoryStatus::ValueAbsent), (Memory::RamTarget, MemoryStatus::ValuePresent)];
    Behavior::new(RamTarget { rammer, targeting, speed, ram_direction: [0.0; 3] }, entry, 200, 200).boxed()
}

fn ram_target_pos(sim: &Sim, me: usize) -> Option<[f64; 3]> {
    match sim.brain(me).get(Memory::RamTarget) {
        Some(MemoryValue::Vec3(v)) => Some(*v),
        _ => None,
    }
}

impl RamTarget {
    /// `hasRammedHornBreakingBlock`: the block a step ahead along its horizontal motion, or the
    /// one above that, snaps goat horns.
    fn rammed_horn_breaking_block(sim: &Sim, me: usize) -> bool {
        let v = sim.entities[me].vel;
        let len = (v[0] * v[0] + v[2] * v[2]).sqrt();
        let n = if len < 1.0e-5 { [0.0; 2] } else { [v[0] / len, v[2] / len] };
        let p = sim.entities[me].pos;
        let at = containing(p[0] + n[0], p[1], p[2] + n[1]);
        let snaps = |q: Pos| sim.p.info(sim.get(q)).has_tag("minecraft:snaps_goat_horn");
        snaps(at) || snaps(at.above())
    }

    /// `finishRam`: the next ram is a drawn time away (the level's generator).
    fn finish_ram(&self, sim: &mut Sim, me: usize) {
        let (lo, hi) = (self.rammer.time_between_rams)(sim, me);
        // RANDOM: `getTimeBetweenRams.apply(body).sample(level.getRandom())`.
        let cooldown = super::idle::sample(&mut sim.random, lo, hi);
        let b = sim.brain_mut(me);
        b.set(Memory::RamCooldownTicks, MemoryValue::Int(cooldown));
        b.erase(Memory::RamTarget);
    }
}

impl Task for RamTarget {
    fn name(&self) -> &'static str {
        "RamTarget"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.brain(me).has_memory(Memory::RamTarget)
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        sim.brain(me).has_memory(Memory::RamTarget)
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let Some(t) = ram_target_pos(sim, me) else { return };
        let cur = sim.entities[me].block_pos();
        let d = [cur.x as f64 - t[0], 0.0, cur.z as f64 - t[2]];
        let len = (d[0] * d[0] + d[2] * d[2]).sqrt();
        self.ram_direction = if len < 1.0e-5 { [0.0; 3] } else { [d[0] / len, 0.0, d[2] / len] };
        let walk = WalkTarget::to_point(t, self.speed, 0);
        sim.brain_mut(me).set(Memory::WalkTarget, MemoryValue::Walk(walk));
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        // `level.getNearbyEntities(LivingEntity.class, ramTargeting, body, body.getBoundingBox())`.
        let area = sim.entities[me].aabb();
        let targeting = self.targeting;
        let hit = sim
            .living_in(&area, EntityFilter::Living)
            .into_iter()
            .find(|&j| sim.targeting_test(&targeting, Some(me), j));
        if let Some(j) = hit {
            let me_uid = sim.entities[me].uid;
            let uid = sim.entities[j].uid;
            let src = DamageSource {
                kind: "minecraft:mob_attack_no_aggro",
                direct: Some(me_uid),
                causing: Some(me_uid),
                at: None,
            };
            let dmg = sim.living(me).attributes.value("minecraft:attack_damage") as f32;
            if sim.living_hurt(j, &src, dmg) {
                sim.ench_post_attack_effects(j, &src);
            }
            if let Some(j) = sim.index_of(uid) {
                let level = |id: &str| sim.living(me).effect(id).map_or(0, |e| e.amplifier + 1);
                let boost = 0.25f32 * (level("minecraft:speed") - level("minecraft:slowness")) as f32;
                let factor = (sim.living(me).speed * 1.65).clamp(0.2, 3.0) + boost;
                let src = DamageSource { kind: "minecraft:mob_attack", ..src };
                // A blocking target takes half the knockback; blocking it wears the shield again.
                let blocking = if sim.apply_item_blocking(j, &src, dmg).is_some() { 0.5f32 } else { 1.0 };
                let force = (blocking * factor) as f64 * (self.rammer.knockback_force)(sim, me);
                let [xd, _, zd] = self.ram_direction;
                sim.living_knockback(j, force, xd, zd, &src, dmg, false);
            }
            self.finish_ram(sim, me);
        } else if Self::rammed_horn_breaking_block(sim, me) {
            (self.rammer.drop_horn)(sim, me);
            self.finish_ram(sim, me);
        } else {
            let walk = sim.brain(me).walk_target().map(|w| w.target.current_position(sim));
            let ram = ram_target_pos(sim, me);
            let lost_or_reached = match (walk, ram) {
                (Some(w), Some(r)) => {
                    let d = [w[0] - r[0], w[1] - r[1], w[2] - r[2]];
                    d[0] * d[0] + d[1] * d[1] + d[2] * d[2] < 0.25 * 0.25
                }
                _ => true,
            };
            if lost_or_reached {
                self.finish_ram(sim, me);
            }
        }
    }
}

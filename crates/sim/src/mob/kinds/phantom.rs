//! `Phantom`: a flier that circles a point in the sky and swoops down at the highest player it
//! can see, then climbs back to circle again.

use crate::Sim;
use crate::goal_basics;
use crate::mob::goal::{Flags, Goal};
use crate::mob::sensing::{EntityFilter, Targeting, inflate};
use crate::mob::util::{adjusted_tick_delay, atan2, cos, reduced_tick_delay, sin, wrap_degrees};
use crate::mob::{LookKind, MobExt, MobKind, MobState, MoveKind, SpawnReason};
use rdk_core::Pos;
use rdk_core::data::flags;

/// `minecraft:phantom`.
#[derive(Debug)]
pub struct Phantom;

/// `Phantom.TICKS_PER_FLAP`: `Mth.ceil(24.166098F)`.
const TICKS_PER_FLAP: i64 = 25;

/// `Phantom.AttackPhase`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttackPhase {
    Circle,
    Swoop,
}

/// What a phantom keeps: its size (`ID_SIZE`), `moveTargetPoint`, `anchorPoint`,
/// `attackPhase`, and its move control's `speed`.
#[derive(Clone, Debug)]
pub struct PhantomExt {
    pub size: i32,
    pub move_target: [f64; 3],
    pub anchor: Option<Pos>,
    pub phase: AttackPhase,
    pub speed: f32,
}

impl MobExt for PhantomExt {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl Sim {
    fn phantom(&self, i: usize) -> &PhantomExt {
        self.mob_ext::<PhantomExt>(i).expect("a phantom")
    }

    fn phantom_mut(&mut self, i: usize) -> &mut PhantomExt {
        self.mob_ext_mut::<PhantomExt>(i).expect("a phantom")
    }

    /// `Phantom.setPhantomSize`: clamped to 0..=64; a change resizes it and sets its attack
    /// damage to `6 + size` (`updatePhantomSizeInfo`, from `onSyncedDataUpdated`).
    pub fn phantom_set_size(&mut self, uid: u64, size: i32) {
        let Some(i) = self.index_of(uid) else { return };
        let size = size.clamp(0, 64);
        if self.phantom(i).size == size {
            return;
        }
        let old = self.entities[i].size();
        self.phantom_mut(i).size = size;
        self.living_mut(i).attributes.set_base("minecraft:attack_damage", (6 + size) as f64);
        super::fish::refresh_dimensions(self, i, old);
    }

    /// `Phantom.getPhantomSize`.
    pub fn phantom_size(&self, uid: u64) -> Option<i32> {
        self.index_of(uid).and_then(|i| self.mob_ext::<PhantomExt>(i)).map(|p| p.size)
    }

    /// `Phantom.attackPhase`: true while swooping.
    pub fn phantom_swooping(&self, uid: u64) -> bool {
        self.index_of(uid).and_then(|i| self.mob_ext::<PhantomExt>(i)).is_some_and(|p| p.phase == AttackPhase::Swoop)
    }

    /// `Phantom.anchorPoint`.
    pub fn phantom_anchor(&self, uid: u64) -> Option<Pos> {
        self.index_of(uid).and_then(|i| self.mob_ext::<PhantomExt>(i)).and_then(|p| p.anchor)
    }

    /// `Phantom.moveTargetPoint`.
    pub fn phantom_move_target(&self, uid: u64) -> Option<[f64; 3]> {
        self.index_of(uid).and_then(|i| self.mob_ext::<PhantomExt>(i)).map(|p| p.move_target)
    }

    /// `Level.getHeightmapPos(MOTION_BLOCKING or MOTION_BLOCKING_NO_LEAVES, pos)`: the block
    /// above the highest that blocks motion or holds fluid (leaves skipped if `no_leaves`), or the
    /// bottom of the world.
    pub(crate) fn heightmap_pos(&self, p: Pos, no_leaves: bool) -> Pos {
        for y in (self.min_y()..=self.max_y()).rev() {
            let s = self.get(Pos::new(p.x, y, p.z));
            // `blocksMotion`: solid, but not cobweb or a bamboo sapling.
            let id = &self.p.info(s).id;
            let blocks =
                self.p.has_flag(s, flags::SOLID) && id != "minecraft:cobweb" && id != "minecraft:bamboo_sapling";
            if (blocks || self.p.has_flag(s, flags::FLUID))
                && !(no_leaves && self.p.info(s).has_tag("minecraft:leaves"))
            {
                return Pos::new(p.x, y + 1, p.z);
            }
        }
        Pos::new(p.x, self.min_y(), p.z)
    }

    /// `LivingEntity.travelFlying(input, fluidSpeed, airSpeed)`: of the fluids it is in, the one
    /// with the lowest drag factor (`EntityFluidInteraction.getDrag`) slows it.
    pub(crate) fn travel_flying(&mut self, i: usize, input: [f64; 3], fluid: f32, air: f32) {
        let e = &self.entities[i];
        let (speed, scale) = if e.in_lava > 0.0 {
            (fluid, 0.5)
        } else if e.in_water > 0.0 {
            (fluid, 0.8f32 as f64)
        } else {
            (air, 0.91f32 as f64)
        };
        self.move_relative(i, speed, input);
        let v = self.entities[i].vel;
        self.entity_move(i, v);
        let v = &mut self.entities[i].vel;
        *v = [v[0] * scale, v[1] * scale, v[2] * scale];
    }

    /// `Phantom.canAttack(level, target, TargetingConditions.DEFAULT)`.
    fn phantom_can_attack(&mut self, i: usize, t: usize) -> bool {
        self.targeting_test(&Targeting::combat(), Some(i), t)
    }

    /// `PhantomMoveTargetGoal.touchingTarget`.
    fn phantom_touching_target(&self, i: usize) -> bool {
        let p = self.entities[i].pos;
        crate::mob::util::dist_sqr(self.phantom(i).move_target, p) < 4.0
    }
}

impl MobKind for Phantom {
    /// `Phantom.onClimbable`.
    fn on_climbable(&self, _m: &MobState) -> Option<bool> {
        Some(false)
    }

    /// `Phantom.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let m = sim.mob_mut(i);
        m.goals.add(1, AttackStrategyGoal { next_sweep_tick: 0 });
        m.goals.add(2, SweepAttackGoal { scared_of_cat: false, cat_search_tick: 0 });
        m.goals.add(3, CircleAroundAnchorGoal { angle: 0.0, distance: 0.0, height: 0.0, clockwise: 0.0 });
        m.targets.add(1, AttackPlayerTargetGoal { next_scan_tick: reduced_tick_delay(20) });
    }

    fn move_kind(&self) -> MoveKind {
        MoveKind::Custom
    }

    fn look_kind(&self) -> LookKind {
        LookKind::Custom
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(PhantomExt {
            size: 0,
            move_target: [0.0; 3],
            anchor: None,
            phase: AttackPhase::Circle,
            speed: 0.1,
        }))
    }

    /// `Phantom.finalizeSpawn`: the anchor five blocks above; size 0 changes nothing.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        let above = sim.entities[i].block_pos().offset_n(rdk_core::Dir::Up, 5);
        sim.phantom_mut(i).anchor = Some(above);
        sim.mob_finalize_spawn(i, reason);
    }

    /// `Phantom.getDefaultDimensions`: `scale(1.0F + 0.15F * size)`.
    fn dims(&self, m: &MobState, base: (f32, f32, f32)) -> (f32, f32, f32) {
        let size = m.ext.as_ref().and_then(|e| e.as_any().downcast_ref::<PhantomExt>()).map_or(0, |p| p.size);
        let k = 1.0 + 0.15 * size as f32;
        (base.0 * k, base.1 * k, base.2 * k)
    }

    /// `Phantom.travel`: `travelFlying(input, 0.2F)`. (`onClimbable` is false, which only the
    /// travel it replaces would ask.)
    fn travel(&self, sim: &mut Sim, i: usize, input: [f64; 3]) -> bool {
        sim.travel_flying(i, input, 0.02, 0.2);
        true
    }

    fn checks_fall_damage(&self) -> bool {
        false
    }

    /// `Phantom.isFlapping`.
    fn is_flapping(&self, sim: &Sim, i: usize) -> bool {
        let e = &sim.entities[i];
        (sim.entity_number(i) as i64 * 3 + e.ticks as i64) % TICKS_PER_FLAP == 0
    }

    /// `PhantomBodyRotationControl.clientTick`.
    fn body_tick(&self, sim: &mut Sim, i: usize) {
        let l = sim.living_mut(i);
        l.y_head_rot = l.y_body_rot;
        l.y_body_rot = l.y_rot;
    }

    /// `PhantomLookControl.tick` does nothing.
    fn custom_look_tick(&self, _sim: &mut Sim, _i: usize) {}

    /// `PhantomMoveControl.tick`: turns toward `moveTargetPoint` at most 4 degrees a tick,
    /// speeding up while it flies straight.
    fn custom_move_tick(&self, sim: &mut Sim, i: usize) {
        if sim.entities[i].horizontal_collision {
            sim.living_mut(i).y_rot += 180.0;
            sim.phantom_mut(i).speed = 0.1;
        }
        let p = sim.entities[i].pos;
        let t = sim.phantom(i).move_target;
        let (mut tdx, tdy, mut tdz) = (t[0] - p[0], t[1] - p[1], t[2] - p[2]);
        let mut sd = (tdx * tdx + tdz * tdz).sqrt();
        if sd.abs() <= 1.0e-5f32 as f64 {
            return;
        }
        let scale = 1.0 - (tdy * 0.7f32 as f64).abs() / sd;
        tdx *= scale;
        tdz *= scale;
        sd = (tdx * tdx + tdz * tdz).sqrt();
        let sd2 = (tdx * tdx + tdz * tdz + tdy * tdy).sqrt();
        let prev = sim.living(i).y_rot;
        let angle = atan2(tdz, tdx) as f32;
        let a = wrap_degrees(prev + 90.0);
        let b = wrap_degrees(angle * (180.0f32 / std::f32::consts::PI));
        let yaw = approach_degrees(a, b, 4.0) - 90.0;
        let l = sim.living_mut(i);
        l.y_rot = yaw;
        l.y_body_rot = yaw;
        let mut speed = sim.phantom(i).speed;
        if wrap_degrees(yaw - prev).abs() < 3.0 {
            speed = approach(speed, 1.8, 0.005 * (1.8 / speed));
        } else {
            speed = approach(speed, 0.2, 0.025);
        }
        sim.phantom_mut(i).speed = speed;
        let x_rot = (-(atan2(-tdy, sd) * 180.0f32 as f64 / std::f32::consts::PI as f64)) as f32;
        sim.living_mut(i).x_rot = x_rot;
        let move_angle = yaw + 90.0;
        let rad = std::f32::consts::PI / 180.0;
        let txd = (speed * cos((move_angle * rad) as f64)) as f64 * (tdx / sd2).abs();
        let tzd = (speed * sin((move_angle * rad) as f64)) as f64 * (tdz / sd2).abs();
        let tyd = (speed * sin((x_rot * rad) as f64)) as f64 * (tdy / sd2).abs();
        let m = sim.entities[i].vel;
        sim.entities[i].vel = [m[0] + (txd - m[0]) * 0.2, m[1] + (tyd - m[1]) * 0.2, m[2] + (tzd - m[2]) * 0.2];
    }
}

/// `Mth.approach`.
fn approach(current: f32, target: f32, inc: f32) -> f32 {
    let inc = inc.abs();
    if current < target { (current + inc).clamp(current, target) } else { (current - inc).clamp(target, current) }
}

/// `Mth.approachDegrees`.
fn approach_degrees(current: f32, target: f32, step: f32) -> f32 {
    let diff = wrap_degrees(target - current);
    approach(current, current + diff, step)
}

/// `Phantom.PhantomAttackPlayerTargetGoal`: every three seconds, the highest player in reach it
/// can attack.
#[derive(Clone, Debug)]
pub struct AttackPlayerTargetGoal {
    next_scan_tick: i32,
}

impl Goal for AttackPlayerTargetGoal {
    goal_basics!("PhantomAttackPlayerTargetGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if self.next_scan_tick > 0 {
            self.next_scan_tick -= 1;
            return false;
        }
        self.next_scan_tick = reduced_tick_delay(60);
        // `getNearbyPlayers(forCombat().range(64.0), this, getBoundingBox().inflate(16, 64, 16))`:
        // players whose feet are inside the box.
        let area = inflate(&sim.entities[me].aabb(), 16.0, 64.0, 16.0);
        let t = Targeting::combat().range(64.0);
        let mut players = Vec::new();
        for j in sim.player_indices() {
            let p = sim.entities[j].pos;
            let inside = (0..3).all(|k| p[k] >= area[k] && p[k] < area[k + 3]);
            if inside && sim.targeting_test(&t, Some(me), j) {
                players.push(j);
            }
        }
        // A stable sort, highest first.
        players.sort_by(|&a, &b| sim.entities[b].pos[1].total_cmp(&sim.entities[a].pos[1]));
        for j in players {
            if sim.phantom_can_attack(me, j) {
                sim.mob_set_target(me, Some(j));
                return true;
            }
        }
        false
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        match sim.mob_target(me) {
            Some(t) => sim.phantom_can_attack(me, t),
            None => false,
        }
    }
}

/// `Phantom.PhantomAttackStrategyGoal`: switches between circling and swooping.
#[derive(Clone, Debug)]
pub struct AttackStrategyGoal {
    next_sweep_tick: i32,
}

impl AttackStrategyGoal {
    /// `setAnchorAboveTarget`.
    fn set_anchor_above_target(sim: &mut Sim, me: usize) {
        if sim.phantom(me).anchor.is_none() {
            return;
        }
        let Some(t) = sim.mob_target(me) else { return };
        let base = sim.entities[t].block_pos();
        // RANDOM: `getTarget().blockPosition().above(20 + Phantom.this.random.nextInt(20))`.
        let up = 20 + sim.entities[me].random.next_int(20);
        let mut a = base.offset_n(rdk_core::Dir::Up, up);
        // `level().getSeaLevel()`.
        let sea_level = sim.dimension_type().sea_level;
        if a.y < sea_level {
            a = Pos::new(a.x, sea_level + 1, a.z);
        }
        sim.phantom_mut(me).anchor = Some(a);
    }
}

impl Goal for AttackStrategyGoal {
    goal_basics!("PhantomAttackStrategyGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        match sim.mob_target(me) {
            Some(t) => sim.phantom_can_attack(me, t),
            None => false,
        }
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.next_sweep_tick = adjusted_tick_delay(false, 10);
        sim.phantom_mut(me).phase = AttackPhase::Circle;
        AttackStrategyGoal::set_anchor_above_target(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        if let Some(a) = sim.phantom(me).anchor {
            let top = sim.heightmap_pos(a, false);
            // RANDOM: `.above(10 + Phantom.this.random.nextInt(20))`.
            let up = 10 + sim.entities[me].random.next_int(20);
            sim.phantom_mut(me).anchor = Some(top.offset_n(rdk_core::Dir::Up, up));
        }
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        if sim.phantom(me).phase != AttackPhase::Circle {
            return;
        }
        self.next_sweep_tick -= 1;
        if self.next_sweep_tick <= 0 {
            sim.phantom_mut(me).phase = AttackPhase::Swoop;
            AttackStrategyGoal::set_anchor_above_target(sim, me);
            // RANDOM: `adjustedTickDelay((8 + Phantom.this.random.nextInt(4)) * 20)`.
            let n = sim.entities[me].random.next_int(4);
            self.next_sweep_tick = adjusted_tick_delay(false, (8 + n) * 20);
            // RANDOM: the swoop sound's `0.95F + Phantom.this.random.nextFloat() * 0.1F`.
            sim.entities[me].random.next_float();
        }
    }
}

/// `Phantom.PhantomSweepAttackGoal`: dives at the target until it hits, bumps into something,
/// is hurt, or a cat is near.
#[derive(Clone, Debug)]
pub struct SweepAttackGoal {
    scared_of_cat: bool,
    cat_search_tick: i32,
}

impl Goal for SweepAttackGoal {
    goal_basics!("PhantomSweepAttackGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.mob_target(me).is_some() && sim.phantom(me).phase == AttackPhase::Swoop
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(t) = sim.mob_target(me) else { return false };
        if !sim.is_alive(t) {
            return false;
        }
        if sim.is_player(t) && (sim.is_spectator(t) || sim.is_creative(t)) {
            return false;
        }
        if !self.can_use(sim, me) {
            return false;
        }
        let ticks = sim.entities[me].ticks as i32;
        if ticks > self.cat_search_tick {
            self.cat_search_tick = ticks + 20;
            let area = inflate(&sim.entities[me].aabb(), 16.0, 16.0, 16.0);
            let cats: Vec<usize> = sim
                .living_in(&area, EntityFilter::Type("minecraft:cat"))
                .into_iter()
                .filter(|&c| sim.is_alive(c))
                .collect();
            for &c in &cats {
                // RANDOM: `cat.hiss()`: `makeSound` draws the cat's `getVoicePitch()`.
                sim.voice_pitch(c);
            }
            self.scared_of_cat = !cats.is_empty();
        }
        !self.scared_of_cat
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_set_target(me, None);
        sim.phantom_mut(me).phase = AttackPhase::Circle;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(t) = sim.mob_target(me) else { return };
        let e = &sim.entities[t];
        let at = [e.pos[0], e.pos[1] + e.size().1 as f64 * 0.5, e.pos[2]];
        sim.phantom_mut(me).move_target = at;
        let g = 0.2f32 as f64;
        let mine = inflate(&sim.entities[me].aabb(), g, g, g);
        if crate::entity::intersects(&mine, &sim.entities[t].aabb()) {
            sim.phantom_mut(me).phase = AttackPhase::Circle;
            if sim.has_line_of_sight(me, t) {
                sim.mob_do_hurt_target(me, t);
            }
            // Level event 1039 (the bite sound) draws nothing on the server.
        } else if sim.entities[me].horizontal_collision || sim.living(me).hurt_time > 0 {
            sim.phantom_mut(me).phase = AttackPhase::Circle;
        }
    }
}

/// `Phantom.PhantomCircleAroundAnchorGoal`.
#[derive(Clone, Debug)]
pub struct CircleAroundAnchorGoal {
    angle: f32,
    distance: f32,
    height: f32,
    clockwise: f32,
}

impl CircleAroundAnchorGoal {
    /// `selectNext`: fifteen degrees further round the anchor.
    fn select_next(&mut self, sim: &mut Sim, me: usize) {
        if sim.phantom(me).anchor.is_none() {
            let here = sim.entities[me].block_pos();
            sim.phantom_mut(me).anchor = Some(here);
        }
        let a = sim.phantom(me).anchor.expect("an anchor");
        self.angle += self.clockwise * 15.0 * (std::f32::consts::PI / 180.0);
        let p = &mut sim.phantom_mut(me).move_target;
        *p = [
            a.x as f64 + (self.distance * cos(self.angle as f64)) as f64,
            a.y as f64 + (-4.0 + self.height) as f64,
            a.z as f64 + (self.distance * sin(self.angle as f64)) as f64,
        ];
    }
}

impl Goal for CircleAroundAnchorGoal {
    goal_basics!("PhantomCircleAroundAnchorGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.mob_target(me).is_none() || sim.phantom(me).phase == AttackPhase::Circle
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let r = &mut sim.entities[me].random;
        // RANDOM: `5.0F + random.nextFloat() * 10.0F`, `-4.0F + random.nextFloat() * 9.0F`,
        // `random.nextBoolean() ? 1.0F : -1.0F`, in that order.
        self.distance = 5.0 + r.next_float() * 10.0;
        self.height = -4.0 + r.next_float() * 9.0;
        self.clockwise = if r.next_bool() { 1.0 } else { -1.0 };
        self.select_next(sim, me);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        // RANDOM: `random.nextInt(adjustedTickDelay(350)) == 0`, then `-4.0F + nextFloat() * 9.0F`.
        if sim.entities[me].random.next_int(adjusted_tick_delay(false, 350)) == 0 {
            self.height = -4.0 + sim.entities[me].random.next_float() * 9.0;
        }
        // RANDOM: `random.nextInt(adjustedTickDelay(250)) == 0`.
        if sim.entities[me].random.next_int(adjusted_tick_delay(false, 250)) == 0 {
            self.distance += 1.0;
            if self.distance > 15.0 {
                self.distance = 5.0;
                self.clockwise = -self.clockwise;
            }
        }
        // RANDOM: `random.nextInt(adjustedTickDelay(450)) == 0`, then `random.nextFloat() * 2.0F
        // * (float) Math.PI`.
        if sim.entities[me].random.next_int(adjusted_tick_delay(false, 450)) == 0 {
            self.angle = sim.entities[me].random.next_float() * 2.0 * std::f32::consts::PI;
            self.select_next(sim, me);
        }
        if sim.phantom_touching_target(me) {
            self.select_next(sim, me);
        }
        let here = sim.entities[me].block_pos();
        let y = sim.entities[me].pos[1];
        if sim.phantom(me).move_target[1] < y && !sim.is_air(sim.get(here.below())) {
            self.height = self.height.max(1.0);
            self.select_next(sim, me);
        }
        if sim.phantom(me).move_target[1] > y && !sim.is_air(sim.get(here.above())) {
            self.height = self.height.min(-1.0);
            self.select_next(sim, me);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `PhantomSweepAttackGoal.tick`: a phantom that touches its target circles again, but bites
    /// only one it can see.
    #[test]
    fn a_phantom_does_not_bite_through_a_wall() {
        for walled in [false, true] {
            let mut sim = super::super::test_sim();
            let player = sim.add_player([1.12, 1.0, 0.5], &Default::default());
            let uid = sim.summon_mob("minecraft:phantom", [2.03, 1.0, 0.5], &Default::default()).unwrap();
            let bars = rdk_core::BlockState::parse("iron_bars[north=true,south=true]").unwrap();
            let bars = sim.p.data.id_of(&bars).unwrap();
            for y in 1..=2 {
                if walled {
                    sim.put(Pos::new(1, y, 0), bars);
                }
            }
            let (me, t) = (sim.index_of(uid).unwrap(), sim.index_of(player).unwrap());
            sim.mob_set_target(me, Some(t));
            sim.phantom_mut(me).phase = AttackPhase::Swoop;
            SweepAttackGoal { scared_of_cat: false, cat_search_tick: 0 }.tick(&mut sim, me);
            assert_eq!(sim.phantom(me).phase, AttackPhase::Circle);
            assert_eq!(sim.living(t).health < 20.0, !walled);
        }
    }

    /// `EntityFluidInteraction.getDrag`: water keeps 0.8 of a flier's speed, lava 0.5, and both at
    /// once the least.
    #[test]
    fn a_flier_in_water_and_lava_is_slowed_as_by_lava() {
        let kept = [
            (["water[level=0]", "water[level=0]"], 0.8f32 as f64),
            (["lava[level=0]", "lava[level=0]"], 0.5),
            (["water[level=0]", "lava[level=0]"], 0.5),
            (["lava[level=0]", "water[level=0]"], 0.5),
            (["air", "air"], 0.91f32 as f64),
        ];
        for (blocks, kept) in kept {
            let mut sim = super::super::test_sim();
            for (x, block) in [-1, 0].into_iter().zip(blocks) {
                let s = sim.p.data.id_of(&rdk_core::BlockState::parse(block).unwrap()).unwrap();
                for (y, z) in [(5, -1), (5, 0), (6, -1), (6, 0)] {
                    sim.put(Pos::new(x, y, z), s);
                }
            }
            let uid = sim.summon_mob("minecraft:phantom", [0.0, 5.2, 0.0], &Default::default()).unwrap();
            let i = sim.index_of(uid).unwrap();
            sim.fluid_interaction(i);
            sim.entities[i].vel = [0.0, 0.125, 0.0];
            sim.travel_flying(i, [0.0; 3], 0.02, 0.2);
            assert_eq!(sim.entities[i].vel, [0.0, 0.125 * kept, 0.0], "{blocks:?}");
        }
    }
}

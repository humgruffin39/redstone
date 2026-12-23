//! `Strider`: a goal-driven animal that walks on lava sources, heads for lava, shivers and
//! slows off warm blocks, breeds on warped fungus, takes a saddle, is boosted by a warped
//! fungus on a stick (`ItemBasedSteering`), and may spawn carrying a zombified piglin or a baby
//! strider.

use super::ZombieGroupData;
use crate::Sim;
use crate::fluids::FluidKind;
use crate::goal_basics;
use crate::living::{Modifier, Operation, Slot};
use crate::mob::group::{GroupData, GroupKind};
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{
    BreedGoal, FollowParentGoal, LookAtPlayerGoal, MoveToBlock, PanicGoal, RandomLookAroundGoal, RandomStrollGoal,
    TemptGoal, item_in_tag,
};
use crate::mob::{EntityFilter, MobExt, MobKind, MobOptions, SpawnReason};
use crate::world::Stack;
use rdk_core::Pos;
use std::any::Any;

/// `minecraft:strider`.
#[derive(Debug)]
pub struct Strider;

/// What a `Strider` keeps: `DATA_SUFFOCATING` and its `ItemBasedSteering` (`boosting`,
/// `boostTime` and `DATA_BOOST_TIME`, the boost's length).
#[derive(Clone, Debug, Default)]
pub struct StriderExt {
    pub suffocating: bool,
    pub boosting: bool,
    pub boost_time: i32,
    pub boost_time_total: i32,
}

impl MobExt for StriderExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn ext(sim: &Sim, i: usize) -> &StriderExt {
    sim.mob_ext::<StriderExt>(i).expect("a strider")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut StriderExt {
    sim.mob_ext_mut::<StriderExt>(i).expect("a strider")
}

/// `SUFFOCATING_MODIFIER`: -0.34 of the base speed.
const SUFFOCATING: &str = "minecraft:suffocating";

fn tempt_items(sim: &Sim, s: &Stack) -> bool {
    item_in_tag(sim, s, "minecraft:strider_tempt_items")
}

/// `isInLava`.
fn in_lava(sim: &Sim, i: usize) -> bool {
    sim.entities[i].in_lava > 0.0
}

fn is_lava(sim: &Sim, p: Pos) -> bool {
    sim.fluid_at(p).is_some_and(|f| f.kind == FluidKind::Lava)
}

fn is_strider(sim: &Sim, j: usize) -> bool {
    sim.is_living(j) && sim.living(j).id == "minecraft:strider"
}

/// `Strider.setSuffocating`: the flag and the speed penalty.
fn set_suffocating(sim: &mut Sim, i: usize, flag: bool) {
    ext_mut(sim, i).suffocating = flag;
    let a = &mut sim.living_mut(i).attributes;
    if flag {
        a.add_modifier(
            "minecraft:movement_speed",
            Modifier { id: SUFFOCATING.into(), amount: -0.34f32 as f64, op: Operation::AddMultipliedBase },
        );
    } else {
        a.remove_modifier("minecraft:movement_speed", SUFFOCATING);
    }
}

/// `StriderGoToLavaGoal`: out of lava, walks to the nearest lava with room to stand above it,
/// recalculating the path every 20 ticks.
#[derive(Clone, Debug)]
struct StriderGoToLavaGoal {
    base: MoveToBlock,
}

/// `isValidTarget`: lava under a block a mob can walk through.
fn lava_target(sim: &Sim, p: Pos) -> bool {
    sim.id_is(sim.get(p), "minecraft:lava")
        && crate::path::is_pathfindable(sim, sim.get(p.above()), crate::path::PathComputationType::Land)
}

impl Goal for StriderGoToLavaGoal {
    goal_basics!("StriderGoToLavaGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::JUMP
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        !in_lava(sim, me) && self.base.can_use(sim, me, lava_target, MoveToBlock::default_next_start_tick)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        !in_lava(sim, me) && lava_target(sim, self.base.block_pos)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    /// `MoveToBlockGoal.tick` with `getMoveToTarget` the lava itself and
    /// `shouldRecalculatePath` every 20.
    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let target = self.base.block_pos;
        if !super::farm_util::closer_to_center_than(target, sim.entities[me].pos, self.base.accepted_distance) {
            self.base.set_reached_target(false);
            self.base.try_ticks += 1;
            if self.base.try_ticks % 20 == 0 {
                let at = [target.x as f64 + 0.5, target.y as f64, target.z as f64 + 0.5];
                sim.mob_move_to(me, at, self.base.speed_modifier);
            }
        } else {
            self.base.set_reached_target(true);
            self.base.try_ticks -= 1;
        }
    }
}

impl MobKind for Strider {
    /// `Strider.nextStep`.
    fn next_step(&self, sim: &Sim, i: usize) -> f32 {
        sim.entities[i].move_dist + 0.6
    }

    /// `Strider.canUseSlot`: the saddle only alive and grown.
    fn can_use_slot(&self, sim: &Sim, i: usize, slot: Slot) -> bool {
        slot != Slot::Saddle || sim.is_alive(i) && !sim.living(i).is_baby()
    }

    /// `Strider.canDispenserEquipIntoSlot`: the saddle, else as `Mob`.
    fn can_dispenser_equip_into_slot(&self, sim: &Sim, i: usize, slot: Slot) -> bool {
        slot == Slot::Saddle || self.can_pick_up_loot(sim, i)
    }

    fn copied(&self) -> bool {
        true
    }

    /// `Strider.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let g = &mut sim.mob_mut(i).goals;
        g.add(1, PanicGoal::new(1.65));
        g.add(2, BreedGoal::new(1.0));
        g.add(3, TemptGoal::new(1.4, tempt_items, false));
        g.add(4, StriderGoToLavaGoal { base: MoveToBlock::with(1.0, 8, 2) });
        g.add(5, FollowParentGoal::new(1.0));
        g.add(7, RandomStrollGoal::with(1.0, 60, true));
        g.add(8, LookAtPlayerGoal::new(EntityFilter::Player, 8.0));
        g.add(8, RandomLookAroundGoal::new());
        g.add(9, LookAtPlayerGoal::new(EntityFilter::Type("minecraft:strider"), 8.0));
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(StriderExt::default()))
    }

    /// The constructor's path costs: no water, lava and fire as open ground.
    fn construct(&self, sim: &mut Sim, i: usize) {
        let m = sim.mob_mut(i);
        m.set_malus(crate::path::PathType::Water, -1.0);
        m.set_malus(crate::path::PathType::Lava, 0.0);
        m.set_malus(crate::path::PathType::FireInNeighbor, 0.0);
        m.set_malus(crate::path::PathType::Fire, 0.0);
    }

    fn stands_on_lava(&self) -> bool {
        true
    }

    fn stable_destination_in_lava(&self) -> bool {
        true
    }

    fn passengers_inherit_malus(&self) -> bool {
        true
    }

    fn sensitive_to_water(&self) -> bool {
        true
    }

    fn is_food(&self, sim: &Sim, stack: &Stack) -> bool {
        item_in_tag(sim, stack, "minecraft:strider_food")
    }

    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        Some((0.45, 0.85, 0.4375))
    }

    /// `getWalkTargetValue`: lava is best; anywhere else is out of the question once in lava.
    fn walk_target_value(&self, sim: &Sim, i: usize, pos: Pos) -> f32 {
        if is_lava(sim, pos) {
            10.0
        } else if in_lava(sim, i) {
            f32::NEG_INFINITY
        } else {
            0.0
        }
    }

    /// `canAddPassenger`: one rider, and not with its eyes in lava.
    fn can_add_passenger(&self, sim: &Sim, i: usize, _passenger: usize) -> bool {
        sim.entities[i].passengers.is_empty() && !sim.entities[i].eye_in_lava
    }

    /// `checkFallDamage`: in lava the fall is forgotten.
    fn check_fall_damage(&self, sim: &mut Sim, i: usize) -> bool {
        if in_lava(sim, i) {
            sim.entities[i].fall_distance = 0.0;
            return true;
        }
        false
    }

    /// `Strider.tick` before `super.tick()`: a happy sound now and then while tempted, else a
    /// retreating one while panicking (each a drawn pitch), then whether it is off warm blocks.
    fn tick_pre(&self, sim: &mut Sim, i: usize) {
        let tempted = sim.mob(i).goals.is_running("TemptGoal");
        // RANDOM: `this.random.nextInt(140) == 0` while tempted; failing that,
        // `nextInt(60) == 0` while panicking; then `makeSound`.
        let happy = tempted && sim.entities[i].random.next_int(140) == 0;
        let sound = happy
            || sim.mob(i).goals.is_running("PanicGoal") && sim.entities[i].random.next_int(60) == 0;
        if sound {
            sim.voice_pitch(i);
        }
        if !sim.mob(i).no_ai {
            let inside = sim.get(sim.entities[i].block_pos());
            let on = sim.get(sim.on_pos(i, 0.2));
            let warm = |s| sim.p.info(s).has_tag("minecraft:strider_warm_blocks");
            let in_warm = warm(inside) || warm(on) || sim.entities[i].in_lava > 0.0;
            let on_warm_strider = sim.entities[i]
                .vehicle
                .and_then(|u| sim.index_of(u))
                .is_some_and(|v| is_strider(sim, v) && !ext(sim, v).suffocating);
            set_suffocating(sim, i, !in_warm && !on_warm_strider);
        }
    }

    /// `Strider.tick` after `super.tick()`: `floatStrider`. On a lava surface with no lava above
    /// it stands; sunk deeper, it rises.
    fn tick_post(&self, sim: &mut Sim, i: usize) {
        if !in_lava(sim, i) {
            return;
        }
        let p = sim.entities[i].block_pos();
        let above = sim.entities[i].pos[1] > p.y as f64 + 0.5 - 1.0e-5f32 as f64;
        if above && !is_lava(sim, p.above()) {
            sim.entities[i].on_ground = true;
        } else {
            let v = sim.entities[i].vel;
            sim.entities[i].vel = [v[0] * 0.5, v[1] * 0.5 + 0.05, v[2] * 0.5];
        }
    }

    /// `Strider.finalizeSpawn`: an adult may carry a zombified piglin (1 in 30, monsters
    /// spawning) with a warped fungus on a stick, saddling the strider, or else a baby strider
    /// (1 in 10), all from the level's generator.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        if sim.living(i).is_baby() {
            sim.mob_finalize_spawn(i, reason);
            return;
        }
        let uid = sim.entities[i].uid;
        // RANDOM: `random.nextInt(30) == 0` on `level.getRandom()`, then (when monsters spawn)
        // the jockey; else `random.nextInt(10) == 0`.
        let piglin = sim.random.next_int(30) == 0 && sim.spawning_monsters();
        if piglin && sim.difficulty_id() == 0 {
            // `EntityType.create` gives no zombified piglin on peaceful: no draw, and the group
            // data stays what it was.
            sim.mob_finalize_spawn(i, reason);
            return;
        }
        if piglin {
            // RANDOM: `Zombie.getSpawnAsBabyOdds(random)`: `random.nextFloat() < 0.05F`.
            let baby = sim.random.next_float() < 0.05;
            let group = ZombieGroupData { is_baby: baby, can_spawn_jockey: false };
            if let Some(j) = spawn_jockey(sim, i, "minecraft:zombified_piglin", |sim, j| {
                sim.zombie_finalize_spawn(j, SpawnReason::Jockey, Some(group));
            }) {
                let stick = sim.stack_of("minecraft:warped_fungus_on_a_stick");
                sim.mob_set_item_slot(j, Slot::MainHand, Some(stick));
                let i = sim.index_of(uid).expect("the strider");
                let saddle = sim.stack_of("minecraft:saddle");
                sim.mob_set_item_slot(i, Slot::Saddle, Some(saddle));
                sim.mob_set_guaranteed_drop(i, Slot::Saddle);
            }
        } else if sim.random.next_int(10) == 0 {
            spawn_jockey(sim, i, "minecraft:strider", |sim, j| {
                sim.mob_mut(j).age = -24000;
                let kind = sim.mob_kind(j);
                kind.finalize_spawn(sim, j, SpawnReason::Jockey);
            });
        }
        // `AgeableMobGroupData(0.5F)`, or `(0.0F)` with a jockey, made anew for every strider: its
        // size is 0, so none is a baby.
        let i = sim.index_of(uid).expect("the strider");
        sim.start_group(GroupData::new(GroupKind::Ageable, Some(0.5)));
        sim.mob_finalize_spawn(i, reason);
    }

    /// `Strider.mobInteract`: with no food in hand, a saddled strider with no rider takes the
    /// player on (not when sneaking); else `Animal`'s feeding, with an eating sound pitch drawn
    /// from its generator; else a saddle goes on.
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        let held = sim.living(player).item(hand).cloned();
        let food = held.as_ref().is_some_and(|s| self.is_food(sim, s));
        let saddled = sim.has_valid_equippable_item_for_slot(i, Slot::Saddle);
        let sneaking = sim.player_state(player).is_some_and(|s| s.crouching);
        if !food && saddled && sim.entities[i].passengers.is_empty() && !sneaking {
            sim.entity_start_riding(player, i, false);
            return true;
        }
        if sim.animal_mob_interact(i, player, hand) {
            if food && !sim.living(i).silent {
                // RANDOM: `1.0F + (this.random.nextFloat() - this.random.nextFloat()) * 0.2F`.
                let r = &mut sim.entities[i].random;
                r.next_float();
                r.next_float();
            }
            return true;
        }
        // `isEquippableInSlot(stack, SADDLE)`, then `Equippable.equipOnTarget`.
        if held.as_ref().is_some_and(|s| s.item == "minecraft:saddle") {
            let uid = sim.entities[i].uid;
            if sim.saddle_strider(uid) {
                sim.use_player_item(player, hand);
                return true;
            }
        }
        false
    }

    /// `getControllingPassenger`: a player riding the saddle with a warped fungus on a stick in
    /// either hand.
    fn controlling_player(&self, sim: &Sim, i: usize) -> Option<usize> {
        if !sim.has_valid_equippable_item_for_slot(i, Slot::Saddle) {
            return None;
        }
        let p = sim.entities[i].passengers.first().and_then(|u| sim.index_of(*u))?;
        let holds = [Slot::MainHand, Slot::OffHand]
            .iter()
            .any(|&s| sim.living(p).item(s).is_some_and(|st| st.item == "minecraft:warped_fungus_on_a_stick"));
        (sim.is_player(p) && holds).then_some(p)
    }

    /// `travelRidden` on the server: `tickRidden` turns it the rider's way and runs the boost
    /// down; the rider's client moves it, so here it stands still.
    fn travel_ridden(&self, sim: &mut Sim, i: usize, player: usize) {
        let (y, x) = (sim.living(player).y_rot, sim.living(player).x_rot * 0.5);
        let l = sim.living_mut(i);
        l.y_rot = y % 360.0;
        l.x_rot = x % 360.0;
        l.y_rot_o = l.y_rot;
        l.y_body_rot = l.y_rot;
        l.y_head_rot = l.y_rot;
        // `ItemBasedSteering.tickBoost`.
        let e = ext_mut(sim, i);
        if e.boosting {
            let t = e.boost_time;
            e.boost_time += 1;
            if t > e.boost_time_total {
                e.boosting = false;
                e.boost_time_total = 0;
            }
        }
        sim.entities[i].vel = [0.0; 3];
        let p = sim.entities[i].block_pos();
        sim.note(p, "a strider a player rides moves as the player's client steers it, which the simulator does not have");
    }

    /// `Strider.getDismountLocationForPassenger`: the first floor beside it, in five directions
    /// around the rider's facing and down past its feet, that is not lava and where the rider
    /// fits; else on top of it.
    fn dismount_location(&self, sim: &mut Sim, i: usize, passenger: usize) -> Option<[f64; 3]> {
        let e = &sim.entities[i];
        let (w, pw) = (e.size().0 as f64, sim.entities[passenger].size().0 as f64);
        let yr = sim.entity_y_rot(passenger);
        let dirs = [yr, yr - 22.5, yr + 22.5, yr - 45.0, yr + 45.0].map(|d| Sim::escape_vector(w, pw, d));
        let (pos, b) = (e.pos, e.aabb());
        let (top, bottom) = (b[4], b[1] - 0.5);
        let mut targets: Vec<Pos> = Vec::new();
        for d in dirs {
            let mut p = Pos::new(crate::entity::cell(e.pos[0] + d[0]), crate::entity::cell(top), crate::entity::cell(e.pos[2] + d[2]));
            let mut y = top;
            while y > bottom {
                if !targets.contains(&p) {
                    targets.push(p);
                }
                p = p.below();
                y -= 1.0;
            }
        }
        for t in targets {
            if is_lava(sim, t) {
                continue;
            }
            let floor = Sim::floor_height(&sim.block_shape(t), || sim.block_shape(t.below()));
            if !Sim::floor_valid(floor) {
                continue;
            }
            let at = [t.x as f64 + 0.5, t.y as f64 + floor, t.z as f64 + 0.5];
            for &pose in sim.dismount_poses(passenger) {
                if sim.can_dismount_to(passenger, &sim.box_for_pose(passenger, pose, at)) {
                    sim.set_player_pose(passenger, pose);
                    return Some(at);
                }
            }
        }
        Some([pos[0], b[4], pos[2]])
    }
}

/// `Strider.spawnJockey`: the rider is made where the strider is, facing its way, finalized by
/// `finalize`, and gets on.
fn spawn_jockey(sim: &mut Sim, i: usize, id: &str, finalize: impl FnOnce(&mut Sim, usize)) -> Option<usize> {
    let at = sim.entities[i].pos;
    let uid = sim.entities[i].uid;
    let yr = sim.living(i).y_rot;
    let opts = MobOptions { reason: None, ..Default::default() };
    let juid = sim.summon_mob(id, at, &opts)?;
    let j = sim.index_of(juid)?;
    {
        let l = sim.living_mut(j);
        l.y_rot = yr;
        l.y_rot_o = yr;
        l.x_rot = 0.0;
        l.x_rot_o = 0.0;
    }
    sim.outside_group(|sim| finalize(sim, j));
    let (j, i) = (sim.index_of(juid)?, sim.index_of(uid)?);
    sim.entity_start_riding(j, i, true);
    sim.index_of(juid)
}

impl Sim {
    /// A player puts a saddle on strider `uid` (`Equippable.equipOnTarget`): only a living adult
    /// with no saddle takes it, as a guaranteed drop. Returns whether it did.
    pub fn saddle_strider(&mut self, uid: u64) -> bool {
        let Some(i) = self.index_of(uid).filter(|&i| self.is_mob(i)) else { return false };
        if self.mob_ext::<StriderExt>(i).is_none() {
            return false;
        }
        if !self.is_alive(i) || self.living(i).is_baby() || self.living(i).item(Slot::Saddle).is_some() {
            return false;
        }
        let st = self.stack_of("minecraft:saddle");
        self.mob_set_item_slot(i, Slot::Saddle, Some(st));
        self.mob_set_guaranteed_drop(i, Slot::Saddle);
        true
    }

    /// `Strider.boost`, as a rider's warped fungus on a stick does: unless already boosting, a
    /// boost whose length is drawn. Returns whether it started one.
    pub fn strider_boost(&mut self, uid: u64) -> bool {
        let Some(i) = self.index_of(uid).filter(|&i| self.is_mob(i)) else { return false };
        if self.mob_ext::<StriderExt>(i).is_none_or(|e| e.boosting) {
            return false;
        }
        // RANDOM: `ItemBasedSteering.boost`: `random.nextIntBetweenInclusive(140, 700)`, on the
        // strider's generator.
        let total = self.entities[i].random.next_int_between(140, 700);
        let e = ext_mut(self, i);
        e.boosting = true;
        e.boost_time = 0;
        e.boost_time_total = total;
        true
    }

    /// Whether a strider is cold (`isSuffocating`), for tests.
    pub fn strider_suffocating(&self, uid: u64) -> Option<bool> {
        let i = self.index_of(uid)?;
        self.mob_ext::<StriderExt>(i).map(|e| e.suffocating)
    }
}

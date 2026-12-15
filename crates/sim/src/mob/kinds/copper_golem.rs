//! `CopperGolem`, with `CopperGolemAi` and `TransportItemsBetweenContainers`: a golem built from
//! a copper block and a carved pumpkin that carries items, up to 16 at a time, from copper
//! chests to chests and trapped chests, opening each for three seconds (which a trapped chest
//! signals). It weathers over days unless waxed, an axe or lightning scrapes it back, and fully
//! oxidized it may turn into a statue where it stands.

use crate::Sim;
use crate::entity::{Aabb, intersects};
use crate::level::flag;
use crate::living::{DamageSource, Slot};
use crate::mob::brain::behaviors::poi::interact_with_door;
use crate::mob::brain::behaviors::{
    animal_panic, count_down_cooldown_ticks, look_at_target_sink, move_to_target_sink, random_stroll_within,
    set_entity_look_target_sometimes,
};
use crate::mob::brain::memory::{PositionTracker, WalkTarget};
use crate::mob::brain::{
    Activity, Behavior, Brain, DoNothing, HurtBySensor, Memory, MemoryStatus, MemoryValue, NearestLivingEntitySensor,
    Task, priorities, run_one,
};
use crate::mob::goals::item_in_tag;
use crate::mob::{MobExt, MobKind};
use crate::path::PathType;
use crate::world::{Data, Stack};
use rdk_core::data::StateId;
use rdk_core::{Dir, Pos};
use std::any::Any;

/// `CopperGolem.IGNORE_WEATHERING_TICK`: waxed.
const IGNORE_WEATHERING_TICK: i64 = -2;
/// `CopperGolem.UNSET_WEATHERING_TICK`.
const UNSET_WEATHERING_TICK: i64 = -1;
/// `CopperGolem.WEATHERING_TICK_FROM` and `WEATHERING_TICK_TO`.
const WEATHERING_TICK_FROM: i32 = 504000;
const WEATHERING_TICK_TO: i32 = 552000;
/// `CopperGolem.TURN_TO_STATUE_CHANCE`.
const TURN_TO_STATUE_CHANCE: f32 = 0.0058;
/// `CopperGolem.getContainerInteractionRange`.
const CONTAINER_INTERACTION_RANGE: f64 = 3.0;
/// `WeatheringCopper.WeatherState`, in order.
pub const WEATHER_STATES: [&str; 4] = ["unaffected", "exposed", "weathered", "oxidized"];
/// `CopperGolemStatueBlock.Pose`, in order.
const POSES: [&str; 4] = ["standing", "sitting", "running", "star"];

/// `CopperGolemState`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CopperGolemState {
    #[default]
    Idle,
    GettingItem,
    GettingNoItem,
    DroppingItem,
    DroppingNoItem,
}

/// A copper golem's own state.
#[derive(Clone, Debug)]
pub struct CopperGolemExt {
    /// `DATA_WEATHER_STATE`, as an index into [`WEATHER_STATES`].
    pub weather: usize,
    /// `COPPER_GOLEM_STATE`.
    pub state: CopperGolemState,
    /// `openedChestPos`.
    pub opened_chest: Option<Pos>,
    /// `lastLightningBoltUUID`.
    last_bolt: Option<u64>,
    /// `nextWeatheringTick`: -1 unset, -2 waxed.
    pub next_weathering_tick: i64,
}

impl Default for CopperGolemExt {
    fn default() -> CopperGolemExt {
        CopperGolemExt {
            weather: 0,
            state: CopperGolemState::Idle,
            opened_chest: None,
            last_bolt: None,
            next_weathering_tick: UNSET_WEATHERING_TICK,
        }
    }
}

impl MobExt for CopperGolemExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn ext(sim: &Sim, i: usize) -> &CopperGolemExt {
    sim.mob_ext::<CopperGolemExt>(i).expect("a copper golem")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut CopperGolemExt {
    sim.mob_ext_mut::<CopperGolemExt>(i).expect("a copper golem")
}

/// `CopperGolem.hasContainerOpen(container, pos)`: the chest it opened, or that chest's other
/// half.
pub(crate) fn copper_golem_has_container_open(sim: &Sim, j: usize, pos: Pos) -> bool {
    let Some(opened) = sim.mob_ext::<CopperGolemExt>(j).and_then(|x| x.opened_chest) else { return false };
    if opened == pos {
        return true;
    }
    let s = sim.get(opened);
    sim.p.info(s).is_a("ChestBlock")
        && sim.p.text(s, crate::blocks::P::Type) != "single"
        && opened.offset(sim.chest_partner_dir(s)) == pos
}

/// `Direction.fromYRot`.
fn dir_from_y_rot(y_rot: f32) -> Dir {
    match ((y_rot as f64 / 90.0 + 0.5).floor() as i32) & 3 {
        0 => Dir::South,
        1 => Dir::West,
        2 => Dir::North,
        _ => Dir::East,
    }
}

/// `Direction.toYRot`.
fn y_rot_of(d: Dir) -> f32 {
    match d {
        Dir::South => 0.0,
        Dir::West => 90.0,
        Dir::North => 180.0,
        _ => 270.0,
    }
}

// Carrying items between chests.

/// `TransportItemsBetweenContainers.TransportItemState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TransportState {
    Travelling,
    Queuing,
    Interacting,
}

/// `TransportItemsBetweenContainers.ContainerInteractionState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Interaction {
    Take,
    TakeNothing,
    Put,
    PutNothing,
}

/// `TransportItemsBetweenContainers.TransportItemTarget`: the chest, its block entity, the
/// state it had when picked, and its container (its halves, each with the block entity that
/// was there).
#[derive(Clone, Debug)]
struct Target {
    pos: Pos,
    be: u64,
    state: StateId,
    halves: Vec<(Pos, u64)>,
}

/// `TransportItemsBetweenContainers`, as `CopperGolemAi` makes it: from copper chests to chests
/// and trapped chests, within 32 blocks across and 8 up or down, at its walking speed.
#[derive(Clone, Debug)]
pub struct TransportItemsBetweenContainers {
    target: Option<Target>,
    state: TransportState,
    interaction: Option<Interaction>,
    ticks_since_reaching_target: i32,
}

/// `TransportItemsBetweenContainers.TARGET_INTERACTION_TIME`.
const TARGET_INTERACTION_TIME: i32 = 60;
/// `VISITED_POSITIONS_MEMORY_TIME`.
const VISITED_POSITIONS_MEMORY_TIME: i64 = 6000;
/// `TRANSPORTED_ITEM_MAX_STACK_SIZE`.
const TRANSPORTED_ITEM_MAX_STACK_SIZE: u32 = 16;
/// `MAX_VISITED_POSITIONS` and `MAX_UNREACHABLE_POSITIONS`.
const MAX_VISITED_POSITIONS: usize = 10;
const MAX_UNREACHABLE_POSITIONS: usize = 50;
/// `IDLE_COOLDOWN`.
const IDLE_COOLDOWN: i32 = 140;
const SPEED: f32 = 1.0;
const HORIZONTAL_SEARCH_DISTANCE: i32 = 32;
const VERTICAL_SEARCH_DISTANCE: i32 = 8;

impl TransportItemsBetweenContainers {
    fn new() -> TransportItemsBetweenContainers {
        TransportItemsBetweenContainers {
            target: None,
            state: TransportState::Travelling,
            interaction: None,
            ticks_since_reaching_target: 0,
        }
    }

    /// `updateInvalidTarget`: a target no longer valid is dropped for the nearest valid one, or
    /// for a rest.
    fn update_invalid_target(&mut self, sim: &mut Sim, me: usize) -> bool {
        if self.has_valid_target(sim, me) {
            return false;
        }
        self.stop_targeting_current_target(sim, me);
        match self.transport_target(sim, me) {
            Some(t) => {
                let pos = t.pos;
                self.target = Some(t);
                self.on_start_travelling(sim, me);
                self.set_visited_block_pos(sim, me, pos);
            }
            None => self.enter_cooldown_after_no_matching_target_found(sim, me),
        }
        true
    }

    /// `onQueuingForTarget`.
    fn on_queuing_for_target(&mut self, sim: &mut Sim, me: usize, t: &Target) {
        if !is_another_mob_interacting_with_target(sim, t) {
            self.state = TransportState::Travelling;
            self.walk_towards_target(sim, me);
        }
    }

    /// `onTravelToTarget`: it queues behind another at the chest, starts at it, or walks on.
    fn on_travel_to_target(&mut self, sim: &mut Sim, me: usize, t: &Target) {
        let center = center_pos(sim, me);
        if is_within_target_distance(sim, me, 3.0, t, center) && is_another_mob_interacting_with_target(sim, t) {
            stop_in_place(sim, me);
            self.state = TransportState::Queuing;
        } else if is_within_target_distance(sim, me, interaction_range(sim, me), t, center) {
            self.interaction = Some(reached_target_interaction(sim, me, t));
            self.state = TransportState::Interacting;
        } else {
            self.walk_towards_target(sim, me);
        }
    }

    /// `onReachedTarget`: three seconds at the chest, then the items move.
    fn on_reached_target(&mut self, sim: &mut Sim, me: usize, t: &Target) {
        let center = center_pos(sim, me);
        if !is_within_target_distance(sim, me, 2.0, t, center) {
            self.on_start_travelling(sim, me);
            return;
        }
        self.ticks_since_reaching_target += 1;
        self.on_target_interaction(sim, me, t);
        if self.ticks_since_reaching_target >= TARGET_INTERACTION_TIME {
            match reached_target_interaction(sim, me, t) {
                Interaction::Take => self.pick_up_items(sim, me, t),
                Interaction::Put => self.put_down_item(sim, me, t),
                Interaction::TakeNothing | Interaction::PutNothing => self.stop_targeting_current_target(sim, me),
            }
            self.on_start_travelling(sim, me);
        }
    }

    /// `walkTowardsTarget`: `BehaviorUtils.setWalkAndLookTargetMemories(body, pos, speed, 0)`.
    fn walk_towards_target(&mut self, sim: &mut Sim, me: usize) {
        if let Some(t) = &self.target {
            let tracker = PositionTracker::block(t.pos);
            let b = sim.brain_mut(me);
            b.set(Memory::LookTarget, MemoryValue::Look(tracker.clone()));
            b.set(Memory::WalkTarget, MemoryValue::Walk(WalkTarget { target: tracker, speed: SPEED, close_enough: 0 }));
        }
    }

    /// `onStartTravelling`, with `CopperGolemAi.onTravelling`.
    fn on_start_travelling(&mut self, sim: &mut Sim, me: usize) {
        let x = ext_mut(sim, me);
        x.opened_chest = None;
        x.state = CopperGolemState::Idle;
        self.state = TransportState::Travelling;
        self.interaction = None;
        self.ticks_since_reaching_target = 0;
    }

    /// `onTargetInteraction`: it looks at the chest, stands still, and does what the
    /// interaction does at this tick.
    fn on_target_interaction(&mut self, sim: &mut Sim, me: usize, t: &Target) {
        sim.brain_mut(me).set(Memory::LookTarget, MemoryValue::Look(PositionTracker::block(t.pos)));
        stop_in_place(sim, me);
        if let Some(i) = self.interaction {
            let state = match i {
                Interaction::Take => CopperGolemState::GettingItem,
                Interaction::TakeNothing => CopperGolemState::GettingNoItem,
                Interaction::Put => CopperGolemState::DroppingItem,
                Interaction::PutNothing => CopperGolemState::DroppingNoItem,
            };
            on_reached_target_interaction(sim, me, t, state, self.ticks_since_reaching_target);
        }
    }

    /// `getTransportTarget`: the nearest valid chest by its center, walking the chunks around
    /// it and each chunk's block entities in their order; a nearer one replaces it only when
    /// strictly nearer.
    fn transport_target(&mut self, sim: &mut Sim, me: usize) -> Option<Target> {
        let passenger = sim.entities[me].vehicle.is_some();
        let h = if passenger { 1 } else { HORIZONTAL_SEARCH_DISTANCE };
        let v = if passenger { 1 } else { VERTICAL_SEARCH_DISTANCE };
        let bp = sim.entities[me].block_pos();
        let area: Aabb = [
            (bp.x - h) as f64,
            (bp.y - v) as f64,
            (bp.z - h) as f64,
            (bp.x + 1 + h) as f64,
            (bp.y + 1 + v) as f64,
            (bp.z + 1 + h) as f64,
        ];
        let visited = positions(sim, me, Memory::VisitedBlockPositions);
        let unreachable = positions(sim, me, Memory::UnreachableTransportBlockPositions);
        let at = sim.entities[me].pos;
        let (cx, cz) = (bp.x >> 4, bp.z >> 4);
        let r = h.div_euclid(16) + 1;
        let mut best: Option<Target> = None;
        let mut closest = f32::MAX as f64;
        let mut ties = false;
        for z in cz - r..=cz + r {
            for x in cx - r..=cx + r {
                for p in sim.bes.in_chunk(x, z) {
                    if !sim.p.info(sim.get(p)).is_a("ChestBlock") {
                        continue;
                    }
                    let d = dist_to_center_sqr(p, at);
                    if d == closest {
                        ties = true;
                    }
                    if d < closest
                        && let Some(t) = self.target_valid_to_pick(sim, me, p, &visited, &unreachable, &area)
                    {
                        best = Some(t);
                        closest = d;
                        ties = false;
                    }
                }
            }
        }
        if ties && best.is_some() {
            sim.note(
                bp,
                "a copper golem picks between chests equally near in the order their chunk holds them, \
                 which here is the order they were made",
            );
        }
        best
    }

    /// `isTargetValidToPick`.
    fn target_valid_to_pick(
        &self,
        sim: &mut Sim,
        me: usize,
        p: Pos,
        visited: &[Pos],
        unreachable: &[Pos],
        area: &Aabb,
    ) -> Option<Target> {
        let inside = (area[0]..area[3]).contains(&(p.x as f64))
            && (area[1]..area[4]).contains(&(p.y as f64))
            && (area[2]..area[5]).contains(&(p.z as f64));
        if !inside {
            return None;
        }
        let t = possible_target(sim, p)?;
        let valid = is_wanted_block(sim, me, t.state)
            && !connected_targets(sim, &t).iter().any(|q| visited.contains(q) || unreachable.contains(q))
            && !container_locked(sim, t.pos);
        valid.then_some(t)
    }

    /// `hasValidTarget`: of the kind wanted, the same block entity, not blocked, and while
    /// travelling, still reachable (else it is marked unreachable).
    fn has_valid_target(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(t) = self.target.clone() else { return false };
        let of_valid_type = is_wanted_block(sim, me, t.state) && sim.bes.get(t.pos).is_some_and(|b| b.uid == t.be);
        if of_valid_type && !sim.chest_blocked_at(t.pos) {
            if self.state != TransportState::Travelling {
                return true;
            }
            if has_valid_travelling_path(sim, me, &t) {
                return true;
            }
            self.mark_visited_block_pos_as_unreachable(sim, me, t.pos);
        }
        false
    }

    /// `setVisitedBlockPos`.
    fn set_visited_block_pos(&mut self, sim: &mut Sim, me: usize, pos: Pos) {
        let mut visited = positions(sim, me, Memory::VisitedBlockPositions);
        if !visited.contains(&pos) {
            visited.push(pos);
        }
        if visited.len() > MAX_VISITED_POSITIONS {
            self.enter_cooldown_after_no_matching_target_found(sim, me);
        } else {
            let v = MemoryValue::Positions(visited);
            sim.brain_mut(me).set_with_expiry(Memory::VisitedBlockPositions, v, VISITED_POSITIONS_MEMORY_TIME);
        }
    }

    /// `markVisitedBlockPosAsUnreachable`.
    fn mark_visited_block_pos_as_unreachable(&mut self, sim: &mut Sim, me: usize, pos: Pos) {
        let mut visited = positions(sim, me, Memory::VisitedBlockPositions);
        visited.retain(|&p| p != pos);
        let mut unreachable = positions(sim, me, Memory::UnreachableTransportBlockPositions);
        if !unreachable.contains(&pos) {
            unreachable.push(pos);
        }
        if unreachable.len() > MAX_UNREACHABLE_POSITIONS {
            self.enter_cooldown_after_no_matching_target_found(sim, me);
        } else {
            let b = sim.brain_mut(me);
            b.set_with_expiry(
                Memory::VisitedBlockPositions,
                MemoryValue::Positions(visited),
                VISITED_POSITIONS_MEMORY_TIME,
            );
            let u = MemoryValue::Positions(unreachable);
            b.set_with_expiry(Memory::UnreachableTransportBlockPositions, u, VISITED_POSITIONS_MEMORY_TIME);
        }
    }

    /// `pickUpItems`: up to 16 of the first stack, kept when it dies.
    fn pick_up_items(&mut self, sim: &mut Sim, me: usize, t: &Target) {
        let taken = pickup_item_from_container(sim, t);
        sim.mob_set_item_slot(me, Slot::MainHand, taken);
        sim.mob_set_guaranteed_drop(me, Slot::MainHand);
        container_set_changed(sim, t);
        self.clear_memories_after_matching_target_found(sim, me);
    }

    /// `putDownItem`: into the first empty slot or onto stacks of the same item; what is left
    /// stays in its hand.
    fn put_down_item(&mut self, sim: &mut Sim, me: usize, t: &Target) {
        let left = add_items_to_container(sim, me, t);
        container_set_changed(sim, t);
        let empty = left.is_none();
        sim.mob_set_item_slot(me, Slot::MainHand, left);
        if empty {
            self.clear_memories_after_matching_target_found(sim, me);
        } else {
            self.stop_targeting_current_target(sim, me);
        }
    }

    /// `stopTargetingCurrentTarget`.
    fn stop_targeting_current_target(&mut self, sim: &mut Sim, me: usize) {
        self.ticks_since_reaching_target = 0;
        self.target = None;
        sim.mob_nav_stop(me);
        sim.brain_mut(me).erase(Memory::WalkTarget);
    }

    /// `clearMemoriesAfterMatchingTargetFound`.
    fn clear_memories_after_matching_target_found(&mut self, sim: &mut Sim, me: usize) {
        self.stop_targeting_current_target(sim, me);
        let b = sim.brain_mut(me);
        b.erase(Memory::VisitedBlockPositions);
        b.erase(Memory::UnreachableTransportBlockPositions);
    }

    /// `enterCooldownAfterNoMatchingTargetFound`: seven seconds of rest.
    fn enter_cooldown_after_no_matching_target_found(&mut self, sim: &mut Sim, me: usize) {
        self.stop_targeting_current_target(sim, me);
        let b = sim.brain_mut(me);
        b.set(Memory::TransportItemsCooldownTicks, MemoryValue::Int(IDLE_COOLDOWN));
        b.erase(Memory::VisitedBlockPositions);
        b.erase(Memory::UnreachableTransportBlockPositions);
    }

    /// `stop`.
    fn stop_inner(&mut self, sim: &mut Sim, me: usize) {
        self.on_start_travelling(sim, me);
        if let Some(n) = sim.mob_mut(me).nav.as_mut() {
            n.can_path_to_targets_below_surface = false;
        }
    }
}

impl Task for TransportItemsBetweenContainers {
    fn name(&self) -> &'static str {
        "TransportItemsBetweenContainers"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.mob(me).leash_holder.is_none()
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        !sim.brain(me).has_memory(Memory::TransportItemsCooldownTicks)
            && !sim.is_panicking(me)
            && sim.mob(me).leash_holder.is_none()
    }

    fn times_out(&self) -> bool {
        false
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if let Some(n) = sim.mob_mut(me).nav.as_mut() {
            n.can_path_to_targets_below_surface = true;
        }
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let updated = self.update_invalid_target(sim, me);
        let Some(t) = self.target.clone() else {
            self.stop_inner(sim, me);
            return;
        };
        if updated {
            return;
        }
        if self.state == TransportState::Queuing {
            self.on_queuing_for_target(sim, me, &t);
        }
        if self.state == TransportState::Travelling {
            self.on_travel_to_target(sim, me, &t);
        }
        if self.state == TransportState::Interacting {
            self.on_reached_target(sim, me, &t);
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        self.stop_inner(sim, me);
    }
}

/// The positions a memory holds.
fn positions(sim: &Sim, me: usize, m: Memory) -> Vec<Pos> {
    match sim.brain(me).get(m) {
        Some(MemoryValue::Positions(v)) => v.clone(),
        _ => Vec::new(),
    }
}

/// `BlockPos.distToCenterSqr(position)`.
fn dist_to_center_sqr(p: Pos, at: [f64; 3]) -> f64 {
    let d = [p.x as f64 + 0.5 - at[0], p.y as f64 + 0.5 - at[1], p.z as f64 + 0.5 - at[2]];
    d[0] * d[0] + d[1] * d[1] + d[2] * d[2]
}

/// `TransportItemTarget.tryCreatePossibleTarget`: a chest with a container (not blocked).
fn possible_target(sim: &Sim, p: Pos) -> Option<Target> {
    let be = sim.bes.get(p)?.uid;
    let state = sim.get(p);
    let halves = sim.chest_halves(p, false)?;
    let halves = halves.into_iter().filter_map(|h| sim.bes.get(h).map(|b| (h, b.uid))).collect();
    Some(Target { pos: p, be, state, halves })
}

/// `getConnectedTargets`: the chest and the other half of a double chest, when that half
/// makes a target itself.
fn connected_targets(sim: &Sim, t: &Target) -> Vec<Pos> {
    let mut out = vec![t.pos];
    if sim.p.info(t.state).is_a("ChestBlock") && sim.p.text(t.state, crate::blocks::P::Type) != "single" {
        let other = t.pos.offset(sim.chest_partner_dir(t.state));
        if possible_target(sim, other).is_some() {
            out.push(other);
        }
    }
    out
}

/// `isContainerLocked`: a lock other than none.
fn container_locked(sim: &Sim, p: Pos) -> bool {
    match sim.be_tag(p, "lock") {
        None => false,
        Some(rdk_core::nbt::Nbt::Compound(m)) => !m.is_empty(),
        Some(_) => true,
    }
}

/// `isWantedBlock`: with its hand empty, a copper chest; holding something, a chest or a
/// trapped chest.
fn is_wanted_block(sim: &Sim, me: usize, s: StateId) -> bool {
    let info = sim.p.info(s);
    if is_picking_up_items(sim, me) {
        info.has_tag("minecraft:copper_chests")
    } else {
        info.id == "minecraft:chest" || info.id == "minecraft:trapped_chest"
    }
}

/// `isPickingUpItems`.
fn is_picking_up_items(sim: &Sim, me: usize) -> bool {
    sim.living(me).item(Slot::MainHand).is_none()
}

/// `getInteractionRange`: further once its path is done.
fn interaction_range(sim: &Sim, me: usize) -> f64 {
    let done = sim.mob(me).nav.as_ref().and_then(|n| n.path()).is_some_and(|p| p.is_done());
    if done { 1.0 } else { 0.5 }
}

/// `getCenterPos`: its feet raised by half its height.
fn center_pos(sim: &Sim, me: usize) -> [f64; 3] {
    let e = &sim.entities[me];
    let b = e.aabb();
    [e.pos[0], e.pos[1] + (b[4] - b[1]) / 2.0, e.pos[2]]
}

/// `isWithinTargetDistance`: its box at `from` meets the chest's collision bounds, widened by
/// `distance` across and half a block up and down.
fn is_within_target_distance(sim: &Sim, me: usize, distance: f64, t: &Target, from: [f64; 3]) -> bool {
    let b = sim.entities[me].aabb();
    let (xs, ys, zs) = (b[3] - b[0], b[4] - b[1], b[5] - b[2]);
    let moved = [
        from[0] - xs / 2.0,
        from[1] - ys / 2.0,
        from[2] - zs / 2.0,
        from[0] + xs / 2.0,
        from[1] + ys / 2.0,
        from[2] + zs / 2.0,
    ];
    let boxes = sim.p.data.boxes(t.state);
    if boxes.is_empty() {
        return false;
    }
    let mut u = boxes[0];
    for bx in &boxes[1..] {
        for k in 0..3 {
            u[k] = u[k].min(bx[k]);
            u[k + 3] = u[k + 3].max(bx[k + 3]);
        }
    }
    let (x, y, z) = (t.pos.x as f64, t.pos.y as f64, t.pos.z as f64);
    let bounds = [
        u[0] - distance + x,
        u[1] - 0.5 + y,
        u[2] - distance + z,
        u[3] + distance + x,
        u[4] + 0.5 + y,
        u[5] + distance + z,
    ];
    intersects(&bounds, &moved)
}

/// `hasValidTravellingPath`: from the end of its path (made now if it has none), it is in reach
/// and sees a face of the chest; without any path it may still find one.
fn has_valid_travelling_path(sim: &mut Sim, me: usize, t: &Target) -> bool {
    let current = sim.mob(me).nav.as_ref().and_then(|n| n.path()).cloned();
    let path = match current {
        Some(p) => Some(p),
        None => {
            let pos = t.pos;
            sim.with_nav(me, |s, nav, pm, r| nav.create_path(s, pm, r, pos, 0))
        }
    };
    let bottom = match path.as_ref().and_then(|p| p.end_node()) {
        Some(n) => [n.x as f64 + 0.5, n.y as f64, n.z as f64 + 0.5],
        None => sim.entities[me].pos,
    };
    let b = sim.entities[me].aabb();
    let from = [bottom[0], bottom[1] + (b[4] - b[1]) / 2.0, bottom[2]];
    let can_reach = is_within_target_distance(sim, me, interaction_range(sim, me), t, from);
    let not_yet = path.is_none() && !can_reach;
    not_yet || can_reach && can_see_any_target_side(sim, me, t, from)
}

/// `canSeeAnyTargetSide`: a line from `eye` to the middle of one of the chest's faces hits the
/// chest first.
fn can_see_any_target_side(sim: &Sim, me: usize, t: &Target, eye: [f64; 3]) -> bool {
    let c = [t.pos.x as f64 + 0.5, t.pos.y as f64 + 0.5, t.pos.z as f64 + 0.5];
    let ctx = sim.coll_ctx(me);
    [Dir::Down, Dir::Up, Dir::North, Dir::South, Dir::West, Dir::East].iter().any(|&d| {
        let v = d.vec();
        let to = [c[0] + 0.5 * v.x as f64, c[1] + 0.5 * v.y as f64, c[2] + 0.5 * v.z as f64];
        let hit = sim.clip_hit(eye, to, &ctx);
        !hit.miss && hit.pos == t.pos
    })
}

/// `isAnotherMobInteractingWithTarget` with `CopperGolemAi.shouldQueueForTarget`: something
/// holds the chest or its other half open.
fn is_another_mob_interacting_with_target(sim: &Sim, t: &Target) -> bool {
    connected_targets(sim, t).into_iter().any(|p| !sim.chest_users(p).is_empty())
}

/// What `doReachedTargetInteraction` decides: with its hand empty, whether the container has
/// anything; holding something, whether the container is empty or has the same item.
fn reached_target_interaction(sim: &Sim, me: usize, t: &Target) -> Interaction {
    let slots = container_slots(sim, t);
    if is_picking_up_items(sim, me) {
        if slots.iter().any(|s| s.is_some()) { Interaction::Take } else { Interaction::TakeNothing }
    } else {
        let hand = sim.living(me).item(Slot::MainHand);
        let same = hand.is_some_and(|h| slots.iter().flatten().any(|s| s.item == h.item));
        if slots.iter().all(|s| s.is_none()) || same { Interaction::Put } else { Interaction::PutNothing }
    }
}

/// The container's slots, first half then second.
fn container_slots(sim: &Sim, t: &Target) -> Vec<Option<Stack>> {
    let mut out = Vec::new();
    for &(p, _) in &t.halves {
        if let Some(Data::Container(inv)) = sim.bes.get(p).map(|b| &b.data) {
            out.extend(inv.items.iter().cloned());
        }
    }
    out
}

/// The half and slot of container slot `slot`.
fn container_slot(sim: &Sim, t: &Target, mut slot: usize) -> Option<(Pos, usize)> {
    for &(p, _) in &t.halves {
        if let Some(Data::Container(inv)) = sim.bes.get(p).map(|b| &b.data) {
            if slot < inv.items.len() {
                return Some((p, slot));
            }
            slot -= inv.items.len();
        }
    }
    None
}

fn set_slot(sim: &mut Sim, p: Pos, slot: usize, st: Option<Stack>) {
    if let Some(Data::Container(inv)) = sim.bes.get_mut(p).map(|b| &mut b.data) {
        inv.items[slot] = st;
    }
}

/// A chest with a loot table not yet rolled fills when touched; the simulator does not roll it.
fn note_loot_table(sim: &mut Sim, t: &Target) {
    for &(p, _) in &t.halves {
        if sim.be_tag(p, "LootTable").is_some() {
            sim.note(
                p,
                "a chest with a loot table fills when the copper golem looks in it; loot tables are not rolled here",
            );
        }
    }
}

/// `pickupItemFromContainer`: `removeItem(slot, min(count, 16))` of the first stack, which
/// marks that half changed.
fn pickup_item_from_container(sim: &mut Sim, t: &Target) -> Option<Stack> {
    note_loot_table(sim, t);
    let slots = container_slots(sim, t);
    let k = slots.iter().position(|s| s.is_some())?;
    let st = slots[k].clone()?;
    let (p, slot) = container_slot(sim, t, k)?;
    let n = st.count.min(TRANSPORTED_ITEM_MAX_STACK_SIZE);
    let rest = st.count - n;
    set_slot(sim, p, slot, (rest > 0).then(|| Stack { count: rest, ..st.clone() }));
    sim.block_entity_changed(p);
    Some(Stack { count: n, ..st })
}

/// `addItemsToContainer`: into the first empty slot whole, or onto stacks of the same item and
/// components; each stack it adds to takes away what that stack had room for, so it may give
/// up more than it put in.
fn add_items_to_container(sim: &mut Sim, me: usize, t: &Target) -> Option<Stack> {
    note_loot_table(sim, t);
    let mut held = sim.living(me).item(Slot::MainHand).cloned()?;
    let slots = container_slots(sim, t);
    for (k, cur) in slots.into_iter().enumerate() {
        let Some((p, slot)) = container_slot(sim, t, k) else { continue };
        match cur {
            None => {
                // `setItem` keeps no more than the stack's most, then marks the half changed.
                let max = held.max.clamp(1, 99);
                let put = Stack { count: held.count.min(max), ..held };
                set_slot(sim, p, slot, Some(put));
                sim.block_entity_changed(p);
                return None;
            }
            Some(mut cs) => {
                let max = cs.max.clamp(1, 99);
                if cs.item == held.item && cs.components == held.components && cs.count < max {
                    let room = max - cs.count;
                    cs.count += room.min(held.count);
                    set_slot(sim, p, slot, Some(cs));
                    sim.block_entity_changed(p);
                    if held.count <= room {
                        return None;
                    }
                    held.count -= room;
                }
            }
        }
    }
    Some(held)
}

/// `container.setChanged()`: each half.
fn container_set_changed(sim: &mut Sim, t: &Target) {
    for &(p, _) in &t.halves {
        sim.block_entity_changed(p);
    }
}

/// Whether half `p` still has the block entity the target was made with: a half whose block
/// entity went is a removed one, which no longer counts openers.
fn half_present(sim: &Sim, p: Pos, uid: u64) -> bool {
    sim.bes.get(p).is_some_and(|b| b.uid == uid)
}

/// `CopperGolemAi.onReachedTargetInteraction`: on the first tick it opens the container and
/// shows `state`; at three seconds it closes a single chest it holds open (a double chest's
/// container lists no one, so the chest notices on its own) and lets go.
fn on_reached_target_interaction(sim: &mut Sim, me: usize, t: &Target, state: CopperGolemState, ticks: i32) {
    if ticks == 1 {
        for &(p, uid) in &t.halves {
            if half_present(sim, p, uid) {
                sim.chest_start_open(p, me, CONTAINER_INTERACTION_RANGE);
            }
        }
        let x = ext_mut(sim, me);
        x.opened_chest = Some(t.pos);
        x.state = state;
    }
    // At 9 ticks the sound plays, which draws nothing.
    if ticks == TARGET_INTERACTION_TIME {
        if let [(p, uid)] = t.halves[..]
            && half_present(sim, p, uid)
            && sim.chest_users(p).contains(&me)
        {
            sim.chest_stop_open(p, me);
        }
        ext_mut(sim, me).opened_chest = None;
    }
}

/// `TransportItemsBetweenContainers.stopInPlace`.
fn stop_in_place(sim: &mut Sim, me: usize) {
    sim.mob_nav_stop(me);
    let l = sim.living_mut(me);
    l.xxa = 0.0;
    l.yya = 0.0;
    // `Mob.setSpeed` sets `zza` too.
    l.speed = 0.0;
    l.zza = 0.0;
    let v = &mut sim.entities[me].vel;
    v[0] = 0.0;
    v[2] = 0.0;
}

// The golem.

/// `CopperGolem.updateWeathering`: it draws when it will next weather, steps a stage when that
/// time comes, and fully oxidized may become a statue.
fn update_weathering(sim: &mut Sim, i: usize) {
    let next = ext(sim, i).next_weathering_tick;
    if next == IGNORE_WEATHERING_TICK {
        return;
    }
    let time = sim.game_time() as i64;
    if next == UNSET_WEATHERING_TICK {
        // RANDOM: `random.nextIntBetweenInclusive(504000, 552000)` on the level's generator.
        let d = sim.random.next_int_between(WEATHERING_TICK_FROM, WEATHERING_TICK_TO) as i64;
        ext_mut(sim, i).next_weathering_tick = time + d;
        return;
    }
    let weather = ext(sim, i).weather;
    let fully = weather == 3;
    if time >= next && !fully {
        let new = weather + 1;
        let next = if new == 3 {
            0
        } else {
            // RANDOM: `random.nextIntBetweenInclusive(504000, 552000)`.
            next + sim.random.next_int_between(WEATHERING_TICK_FROM, WEATHERING_TICK_TO) as i64
        };
        let x = ext_mut(sim, i);
        x.weather = new;
        x.next_weathering_tick = next;
    }
    // `canTurnToStatue`: air where it stands, then the level's draw.
    // RANDOM: `level.getRandom().nextFloat() <= 0.0058F`.
    if fully && sim.is_air(sim.get(sim.entities[i].block_pos())) && sim.random.next_float() <= TURN_TO_STATUE_CHANCE {
        turn_to_statue(sim, i);
    }
}

/// `turnToStatue`: an oxidized statue in a drawn pose, facing its way; what it keeps drops, and
/// it is gone.
fn turn_to_statue(sim: &mut Sim, i: usize) {
    let pos = sim.entities[i].block_pos();
    // RANDOM: `this.random.nextInt(0, Pose.values().length)`.
    let pose = POSES[sim.entities[i].random.next_int(POSES.len() as i32) as usize];
    let facing = dir_from_y_rot(sim.living(i).y_rot);
    let Some(b) = sim.p.data.block_index("minecraft:oxidized_copper_golem_statue") else { return };
    let mut s = sim.p.default_of(b);
    s = sim.p.data.with(s, "copper_golem_pose", pose);
    s = sim.p.with_dir(s, crate::blocks::P::Facing, facing);
    sim.set_block(pos, s, flag::ALL);
    if !sim.p.info(sim.get(pos)).is_a("CopperGolemStatueBlock") || sim.bes.get(pos).is_none() {
        return;
    }
    // `createStatue` copies its name, which the simulator does not keep.
    drop_preserved_equipment(sim, i);
    let at = sim.entities[i].pos;
    let leashed = sim.mob(i).leash_holder.is_some();
    sim.mob_mut(i).leash_holder = None;
    sim.remove_entity(i);
    // The statue sound has a fixed pitch.
    if leashed && sim.p.data.settings.game_rule("entity_drops") != Some("false") {
        // `dropLeash`: a lead where it stood.
        let lead = sim.stack_of("minecraft:lead");
        sim.spawn_item(at, lead, 10);
    }
}

/// `Mob.dropPreservedEquipment`: each piece sure to drop comes off and drops.
pub(crate) fn drop_preserved_equipment(sim: &mut Sim, i: usize) {
    for slot in Slot::ALL {
        let Some(st) = sim.living(i).item(slot).cloned() else { continue };
        if sim.mob(i).drop_chances[slot as usize] > 1.0 {
            sim.mob_set_item_slot(i, slot, None);
            let at = sim.entities[i].pos;
            sim.spawn_item(at, st, 10);
        }
    }
}

/// `CopperGolem`.
#[derive(Debug)]
pub struct CopperGolem;

impl MobKind for CopperGolem {
    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(CopperGolemExt::default()))
    }

    /// The constructor: paths of at least 48 through doors, kept for good, around fire, and a
    /// first rest of three to five seconds drawn.
    fn construct(&self, sim: &mut Sim, i: usize) {
        let pm = sim.path_mob(i);
        if let Some(n) = sim.mob_mut(i).nav.as_mut() {
            n.set_required_path_length(&pm, 48.0);
            n.set_can_open_doors(true);
        }
        let m = sim.mob_mut(i);
        m.persistent = true;
        m.set_malus(PathType::FireInNeighbor, 16.0);
        m.set_malus(PathType::DamagingInNeighbor, 16.0);
        m.set_malus(PathType::Fire, -1.0);
        // RANDOM: `this.getRandom().nextInt(60, 100)`.
        let rest = sim.entities[i].random.next_int_range(60, 100);
        sim.brain_mut(i).set(Memory::TransportItemsCooldownTicks, MemoryValue::Int(rest));
    }

    /// `CopperGolem.BRAIN_PROVIDER` with `CopperGolemAi.getActivities`.
    fn make_brain(&self, sim: &mut Sim, i: usize) -> Option<Brain> {
        let core = priorities(
            0,
            vec![
                animal_panic(1.5, "minecraft:panic_causes").boxed(),
                look_at_target_sink(45, 90),
                move_to_target_sink(None),
                interact_with_door(),
                count_down_cooldown_ticks(Memory::GazeCooldownTicks),
                count_down_cooldown_ticks(Memory::TransportItemsCooldownTicks),
            ],
        );
        let transport = Behavior::with_default_duration(
            TransportItemsBetweenContainers::new(),
            vec![
                (Memory::VisitedBlockPositions, MemoryStatus::Registered),
                (Memory::UnreachableTransportBlockPositions, MemoryStatus::Registered),
                (Memory::TransportItemsCooldownTicks, MemoryStatus::ValueAbsent),
                (Memory::IsPanicking, MemoryStatus::ValueAbsent),
            ],
        )
        .boxed();
        let stroll = run_one(
            sim,
            vec![
                (Memory::WalkTarget, MemoryStatus::ValueAbsent),
                (Memory::TransportItemsCooldownTicks, MemoryStatus::ValuePresent),
            ],
            vec![(random_stroll_within(1.0, 2, 2), 1), (DoNothing::boxed(30, 60), 1)],
        );
        let idle = vec![
            (0, transport),
            (1, set_entity_look_target_sometimes(Some("minecraft:player"), 6.0, (40, 80))),
            (2, stroll.boxed()),
        ];
        let mut b = Brain::new();
        let r = &mut sim.entities[i].random;
        b.add_sensor(r, Box::new(NearestLivingEntitySensor));
        b.add_sensor(r, Box::new(HurtBySensor));
        b.add_activity(Activity::Core, core, Vec::new(), Vec::new());
        b.add_activity(Activity::Idle, idle, Vec::new(), Vec::new());
        b.finish();
        Some(b)
    }

    /// `customServerAiStep`: the brain, then `CopperGolemAi.updateActivity`.
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        sim.brain_tick(i);
        if !sim.is_living(i) || sim.brain_of(i).is_none() {
            return;
        }
        sim.brain_mut(i).set_active_activity_to_first_valid(&[Activity::Idle]);
    }

    /// `tick` after `super.tick()`: weathering.
    fn tick_post(&self, sim: &mut Sim, i: usize) {
        if sim.entities[i].alive {
            update_weathering(sim, i);
        }
    }

    /// `AbstractGolem.getAmbientSoundInterval`; a copper golem has no ambient sound.
    fn ambient_sound_interval(&self, _sim: &Sim, _i: usize) -> i32 {
        120
    }

    fn has_ambient_sound(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// `mobInteract`: an empty hand takes what it carries; shears take its antenna's flower;
    /// honeycomb waxes it; an axe takes the wax off, or else scrapes a stage of weathering off.
    /// Tools do not wear in the simulator.
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        let held = sim.living(player).item(hand).cloned();
        if held.is_none()
            && let Some(carried) = sim.living(i).item(Slot::MainHand).cloned()
        {
            let to = sim.entities[player].pos;
            sim.behavior_throw_item(i, carried, to);
            sim.mob_set_item_slot(i, Slot::MainHand, None);
            return true;
        }
        let item = held.as_ref().map_or("", |s| s.item.as_str());
        if item == "minecraft:shears" && ready_for_shearing(sim, i) {
            let (uid, p) = (sim.entities[i].uid, sim.entities[player].uid);
            sim.shear_mob(uid, Some(p), held.as_ref());
            return true;
        }
        let axe = held.as_ref().is_some_and(|s| item_in_tag(sim, s, "minecraft:axes"));
        let next = ext(sim, i).next_weathering_tick;
        if item == "minecraft:honeycomb" && next != IGNORE_WEATHERING_TICK {
            ext_mut(sim, i).next_weathering_tick = IGNORE_WEATHERING_TICK;
            let kind = sim.mob_kind(i);
            kind.use_player_item(sim, i, player, hand);
            return true;
        }
        if axe && next == IGNORE_WEATHERING_TICK {
            ext_mut(sim, i).next_weathering_tick = UNSET_WEATHERING_TICK;
            return true;
        }
        if axe && ext(sim, i).weather != 0 {
            let x = ext_mut(sim, i);
            x.next_weathering_tick = UNSET_WEATHERING_TICK;
            x.weather -= 1;
            return true;
        }
        false
    }

    /// `Shearable.shear`: the antenna's flower drops from its head.
    fn shear(&self, sim: &mut Sim, i: usize, _tool: Option<&Stack>) -> bool {
        if !ready_for_shearing(sim, i) {
            return false;
        }
        let Some(st) = sim.living(i).item(Slot::Saddle).cloned() else { return false };
        sim.mob_set_item_slot(i, Slot::Saddle, None);
        let p = sim.entities[i].pos;
        sim.spawn_item([p[0], p[1] + 1.5f32 as f64, p[2]], st, 10);
        true
    }

    /// `dropEquipment`: what it keeps drops even when mobs drop no loot.
    fn drop_equipment(&self, sim: &mut Sim, i: usize) {
        drop_preserved_equipment(sim, i);
    }

    /// `actuallyHurt`: it stops what it showed.
    fn after_actually_hurt(&self, sim: &mut Sim, i: usize, _src: &DamageSource, _damage: f32) {
        ext_mut(sim, i).state = CopperGolemState::Idle;
    }

    /// `thunderHit`: `Entity`'s, then each bolt once scrapes a stage of weathering off.
    fn thunder_hit(&self, sim: &mut Sim, i: usize, bolt: u64) -> bool {
        sim.thunder_hit(i);
        if !sim.entities[i].alive || ext(sim, i).last_bolt == Some(bolt) {
            return true;
        }
        let x = ext_mut(sim, i);
        x.last_bolt = Some(bolt);
        if x.weather != 0 {
            x.next_weathering_tick = UNSET_WEATHERING_TICK;
            x.weather -= 1;
        }
        true
    }
}

/// `readyForShearing`: a flower in its antenna.
fn ready_for_shearing(sim: &Sim, i: usize) -> bool {
    sim.living(i).item(Slot::Saddle).is_some_and(|s| item_in_tag(sim, s, "minecraft:shearable_from_copper_golem"))
}

impl Sim {
    /// The weathering of a copper block as `CarvedPumpkinBlock.getWeatherStateFromPattern` reads
    /// it: its own, or its unwaxed block's, or none.
    pub(crate) fn copper_weather_of(&self, s: StateId) -> usize {
        let base = if self.is_weathering_copper(s) {
            Some(s)
        } else {
            self.wax_off(s).map(|b| self.p.default_of(b)).filter(|&b| self.is_weathering_copper(b))
        };
        let age = base
            .and_then(|b| {
                let f = &self.p.info(b).fields;
                f.get("weatherState").or_else(|| f.get("weatheringState")).and_then(|v| v.as_str()).map(str::to_string)
            })
            .unwrap_or_default();
        WEATHER_STATES.iter().position(|w| *w == age).unwrap_or(0)
    }

    /// `CopperGolem.spawn(weatherState)`: built from a copper block of that weathering.
    pub(crate) fn copper_golem_spawn(&mut self, uid: u64, weather: usize) {
        if let Some(i) = self.index_of(uid)
            && let Some(x) = self.mob_ext_mut::<CopperGolemExt>(i)
        {
            x.weather = weather;
        }
        // The spawn sound has a fixed pitch.
    }

    /// `CopperGolemStatueBlockEntity.removeStatue` and its block's `useItemOn` with an axe: a
    /// copper golem stands where the statue was, facing its way, and the statue goes.
    pub(crate) fn statue_to_copper_golem(&mut self, pos: Pos, s: StateId) {
        if self.be_tag(pos, "CustomName").is_some() {
            self.note(pos, "the statue's name goes to the copper golem, which the simulator does not keep");
        }
        let facing = self.p.dir(s, crate::blocks::P::Facing);
        let yrot = y_rot_of(facing);
        let mut opts = crate::mob::MobOptions { reason: None, ..Default::default() };
        opts.living.y_rot = Some(yrot);
        let at = [pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5];
        if let Some(i) = self.summon_mob("minecraft:copper_golem", at, &opts).and_then(|u| self.index_of(u)) {
            let l = self.living_mut(i);
            l.y_head_rot = yrot;
            l.y_body_rot = yrot;
        }
        self.remove_block(pos, false);
    }

    /// Copper golem `uid`: its weathering (an index into [`WEATHER_STATES`]), what it shows,
    /// the chest it holds open, and whether it is waxed.
    pub fn copper_golem_state(&self, uid: u64) -> Option<(usize, CopperGolemState, Option<Pos>, bool)> {
        let i = self.index_of(uid)?;
        let x = self.mob_ext::<CopperGolemExt>(i)?;
        Some((x.weather, x.state, x.opened_chest, x.next_weathering_tick == IGNORE_WEATHERING_TICK))
    }
}

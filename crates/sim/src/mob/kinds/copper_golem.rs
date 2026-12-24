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

/// A waxed golem.
const IGNORE_WEATHERING_TICK: i64 = -2;
const UNSET_WEATHERING_TICK: i64 = -1;
/// `WEATHERING_TICK_FROM` and `WEATHERING_TICK_TO`: 7 to 7.7 hours at 20 ticks a second.
const WEATHERING_TICK_FROM: i32 = 504000;
const WEATHERING_TICK_TO: i32 = 552000;
const TURN_TO_STATUE_CHANCE: f32 = 0.0058;
const CONTAINER_INTERACTION_RANGE: f64 = 3.0;
/// `WeatheringCopper.WeatherState`, in order.
pub const WEATHER_STATES: [&str; 4] = ["unaffected", "exposed", "weathered", "oxidized"];
/// `CopperGolemStatueBlock.Pose`, in order.
const POSES: [&str; 4] = ["standing", "sitting", "running", "star"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CopperGolemState {
    #[default]
    Idle,
    GettingItem,
    GettingNoItem,
    DroppingItem,
    DroppingNoItem,
}

#[derive(Clone, Debug)]
pub struct CopperGolemExt {
    /// An index into [`WEATHER_STATES`].
    pub weather: usize,
    pub state: CopperGolemState,
    pub opened_chest: Option<Pos>,
    /// The uid of the last lightning bolt that struck it.
    last_bolt: Option<u64>,
    /// -1 is unset and -2 is waxed.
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

/// The other half of the opened chest counts as well.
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

fn dir_from_y_rot(y_rot: f32) -> Dir {
    match ((y_rot as f64 / 90.0 + 0.5).floor() as i32) & 3 {
        0 => Dir::South,
        1 => Dir::West,
        2 => Dir::North,
        _ => Dir::East,
    }
}

fn y_rot_of(d: Dir) -> f32 {
    match d {
        Dir::South => 0.0,
        Dir::West => 90.0,
        Dir::North => 180.0,
        _ => 270.0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TransportState {
    Travelling,
    Queuing,
    Interacting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Interaction {
    Take,
    TakeNothing,
    Put,
    PutNothing,
}

/// The container is not kept: it is looked up again each time it is used.
#[derive(Clone, Debug)]
struct Target {
    pos: Pos,
    be: u64,
    state: StateId,
}

impl Target {
    /// The halves follow from the state at the time of picking. None while a half is blocked.
    fn container(&self, sim: &Sim) -> Option<Vec<Pos>> {
        sim.chest_halves_of(self.state, self.pos, false)
    }
}

#[derive(Clone, Debug)]
pub struct TransportItemsBetweenContainers {
    target: Option<Target>,
    state: TransportState,
    interaction: Option<Interaction>,
    ticks_since_reaching_target: i32,
}

const TARGET_INTERACTION_TIME: i32 = 60;
const VISITED_POSITIONS_MEMORY_TIME: i64 = 6000;
const TRANSPORTED_ITEM_MAX_STACK_SIZE: u32 = 16;
const MAX_VISITED_POSITIONS: usize = 10;
const MAX_UNREACHABLE_POSITIONS: usize = 50;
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

    /// Returns whether the target was invalid.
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

    fn on_queuing_for_target(&mut self, sim: &mut Sim, me: usize, t: &Target) {
        if !is_another_mob_interacting_with_target(sim, t) {
            self.state = TransportState::Travelling;
            self.walk_towards_target(sim, me);
        }
    }

    fn on_travel_to_target(&mut self, sim: &mut Sim, me: usize, t: &Target) {
        let center = center_pos(sim, me);
        if is_within_target_distance(sim, me, 3.0, t, center) && is_another_mob_interacting_with_target(sim, t) {
            stop_in_place(sim, me);
            self.state = TransportState::Queuing;
        } else if is_within_target_distance(sim, me, interaction_range(sim, me), t, center) {
            match t.container(sim) {
                Some(c) => {
                    self.interaction = Some(reached_target_interaction(sim, me, &c));
                    self.state = TransportState::Interacting;
                }
                None => self.stop_targeting_current_target(sim, me),
            }
        } else {
            self.walk_towards_target(sim, me);
        }
    }

    fn on_reached_target(&mut self, sim: &mut Sim, me: usize, t: &Target) {
        let center = center_pos(sim, me);
        if !is_within_target_distance(sim, me, 2.0, t, center) {
            self.on_start_travelling(sim, me);
            return;
        }
        self.ticks_since_reaching_target += 1;
        self.on_target_interaction(sim, me, t);
        if self.ticks_since_reaching_target >= TARGET_INTERACTION_TIME {
            let Some(c) = t.container(sim) else {
                self.stop_targeting_current_target(sim, me);
                return;
            };
            match reached_target_interaction(sim, me, &c) {
                Interaction::Take => self.pick_up_items(sim, me, &c),
                Interaction::Put => self.put_down_item(sim, me, &c),
                Interaction::TakeNothing | Interaction::PutNothing => self.stop_targeting_current_target(sim, me),
            }
            self.on_start_travelling(sim, me);
        }
    }

    fn walk_towards_target(&mut self, sim: &mut Sim, me: usize) {
        if let Some(t) = &self.target {
            let tracker = PositionTracker::block(t.pos);
            let b = sim.brain_mut(me);
            b.set(Memory::LookTarget, MemoryValue::Look(tracker.clone()));
            b.set(Memory::WalkTarget, MemoryValue::Walk(WalkTarget { target: tracker, speed: SPEED, close_enough: 0 }));
        }
    }

    /// This includes `CopperGolemAi.onTravelling`.
    fn on_start_travelling(&mut self, sim: &mut Sim, me: usize) {
        let x = ext_mut(sim, me);
        x.opened_chest = None;
        x.state = CopperGolemState::Idle;
        self.state = TransportState::Travelling;
        self.interaction = None;
        self.ticks_since_reaching_target = 0;
    }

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

    /// `getTransportTarget`: chunks and their block entities are walked in the game's order,
    /// because the first of two equally near chests wins.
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
        for z in cz - r..=cz + r {
            for x in cx - r..=cx + r {
                if !sim.chunks.now((x, z)) {
                    continue;
                }
                for p in sim.bes.in_chunk(x, z) {
                    if !sim.p.info(sim.get(p)).is_a("ChestBlock") {
                        continue;
                    }
                    let d = dist_to_center_sqr(p, at);
                    if d < closest
                        && let Some(t) = self.target_valid_to_pick(sim, me, p, &visited, &unreachable, &area)
                    {
                        best = Some(t);
                        closest = d;
                    }
                }
            }
        }
        best
    }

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

    /// A target that cannot be reached is also marked unreachable here.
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

    fn pick_up_items(&mut self, sim: &mut Sim, me: usize, c: &[Pos]) {
        let taken = pickup_item_from_container(sim, c);
        sim.mob_set_item_slot(me, Slot::MainHand, taken);
        sim.mob_set_guaranteed_drop(me, Slot::MainHand);
        container_set_changed(sim, c);
        self.clear_memories_after_matching_target_found(sim, me);
    }

    fn put_down_item(&mut self, sim: &mut Sim, me: usize, c: &[Pos]) {
        let left = add_items_to_container(sim, me, c);
        container_set_changed(sim, c);
        let empty = left.is_none();
        sim.mob_set_item_slot(me, Slot::MainHand, left);
        if empty {
            self.clear_memories_after_matching_target_found(sim, me);
        } else {
            self.stop_targeting_current_target(sim, me);
        }
    }

    fn stop_targeting_current_target(&mut self, sim: &mut Sim, me: usize) {
        self.ticks_since_reaching_target = 0;
        self.target = None;
        sim.mob_nav_stop(me);
        sim.brain_mut(me).erase(Memory::WalkTarget);
    }

    fn clear_memories_after_matching_target_found(&mut self, sim: &mut Sim, me: usize) {
        self.stop_targeting_current_target(sim, me);
        let b = sim.brain_mut(me);
        b.erase(Memory::VisitedBlockPositions);
        b.erase(Memory::UnreachableTransportBlockPositions);
    }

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

fn positions(sim: &Sim, me: usize, m: Memory) -> Vec<Pos> {
    match sim.brain(me).get(m) {
        Some(MemoryValue::Positions(v)) => v.clone(),
        _ => Vec::new(),
    }
}

fn dist_to_center_sqr(p: Pos, at: [f64; 3]) -> f64 {
    let d = [p.x as f64 + 0.5 - at[0], p.y as f64 + 0.5 - at[1], p.z as f64 + 0.5 - at[2]];
    d[0] * d[0] + d[1] * d[1] + d[2] * d[2]
}

fn possible_target(sim: &Sim, p: Pos) -> Option<Target> {
    let be = sim.bes.get(p)?.uid;
    let state = sim.get(p);
    sim.chest_halves(p, false)?;
    Some(Target { pos: p, be, state })
}

/// `getConnectedTargets`: the other half counts only when it makes a target itself.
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

fn container_locked(sim: &Sim, p: Pos) -> bool {
    match sim.be_tag(p, "lock") {
        None => false,
        Some(rdk_core::nbt::Nbt::Compound(m)) => !m.is_empty(),
        Some(_) => true,
    }
}

fn is_wanted_block(sim: &Sim, me: usize, s: StateId) -> bool {
    let info = sim.p.info(s);
    if is_picking_up_items(sim, me) {
        info.has_tag("minecraft:copper_chests")
    } else {
        info.id == "minecraft:chest" || info.id == "minecraft:trapped_chest"
    }
}

fn is_picking_up_items(sim: &Sim, me: usize) -> bool {
    sim.living(me).item(Slot::MainHand).is_none()
}

fn interaction_range(sim: &Sim, me: usize) -> f64 {
    let done = sim.mob(me).nav.as_ref().and_then(|n| n.path()).is_some_and(|p| p.is_done());
    if done { 1.0 } else { 0.5 }
}

fn center_pos(sim: &Sim, me: usize) -> [f64; 3] {
    let e = &sim.entities[me];
    let b = e.aabb();
    [e.pos[0], e.pos[1] + (b[4] - b[1]) / 2.0, e.pos[2]]
}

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

/// Without any path and out of reach, the target stays valid, because a path may still be found.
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

/// `isAnotherMobInteractingWithTarget` with `CopperGolemAi.shouldQueueForTarget`.
fn is_another_mob_interacting_with_target(sim: &Sim, t: &Target) -> bool {
    connected_targets(sim, t).into_iter().any(|p| !sim.chest_users(p).is_empty())
}

fn reached_target_interaction(sim: &mut Sim, me: usize, c: &[Pos]) -> Interaction {
    unpack_loot(sim, c);
    let slots = container_slots(sim, c);
    if is_picking_up_items(sim, me) {
        if slots.iter().any(|s| s.is_some()) { Interaction::Take } else { Interaction::TakeNothing }
    } else {
        let hand = sim.living(me).item(Slot::MainHand);
        let same = hand.is_some_and(|h| slots.iter().flatten().any(|s| s.item == h.item));
        if slots.iter().all(|s| s.is_none()) || same { Interaction::Put } else { Interaction::PutNothing }
    }
}

/// The first half comes before the second.
fn container_slots(sim: &Sim, c: &[Pos]) -> Vec<Option<Stack>> {
    let mut out = Vec::new();
    for &p in c {
        if let Some(Data::Container(inv)) = sim.bes.get(p).map(|b| &b.data) {
            out.extend(inv.items.iter().cloned());
        }
    }
    out
}

/// The half, and the slot in it, for `slot` of the whole container.
fn container_slot(sim: &Sim, c: &[Pos], mut slot: usize) -> Option<(Pos, usize)> {
    for &p in c {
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

/// `getItem` draws the loot table if it is not drawn yet.
fn unpack_loot(sim: &mut Sim, c: &[Pos]) {
    for &p in c {
        sim.unpack_container_loot(p, None);
    }
}

fn pickup_item_from_container(sim: &mut Sim, c: &[Pos]) -> Option<Stack> {
    unpack_loot(sim, c);
    let slots = container_slots(sim, c);
    let k = slots.iter().position(|s| s.is_some())?;
    let st = slots[k].clone()?;
    let (p, slot) = container_slot(sim, c, k)?;
    let n = st.count.min(TRANSPORTED_ITEM_MAX_STACK_SIZE);
    let rest = st.count - n;
    set_slot(sim, p, slot, (rest > 0).then(|| Stack { count: rest, ..st.clone() }));
    sim.block_entity_changed(p);
    Some(Stack { count: n, ..st })
}

fn add_items_to_container(sim: &mut Sim, me: usize, c: &[Pos]) -> Option<Stack> {
    unpack_loot(sim, c);
    let mut held = sim.living(me).item(Slot::MainHand).cloned()?;
    let slots = container_slots(sim, c);
    for (k, cur) in slots.into_iter().enumerate() {
        let Some((p, slot)) = container_slot(sim, c, k) else { continue };
        match cur {
            None => {
                // `setItem` limits the count to the stack's maximum.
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

fn container_set_changed(sim: &mut Sim, c: &[Pos]) {
    for &p in c {
        sim.block_entity_changed(p);
    }
}

/// `CopperGolemAi.onReachedTargetInteraction`. The container of a double chest lists no users, so
/// only a single chest is closed here; a double chest notices on its own.
fn on_reached_target_interaction(sim: &mut Sim, me: usize, t: &Target, state: CopperGolemState, ticks: i32) {
    let Some(c) = t.container(sim) else { return };
    if ticks == 1 {
        for &p in &c {
            sim.chest_start_open(p, me, CONTAINER_INTERACTION_RANGE);
        }
        let x = ext_mut(sim, me);
        x.opened_chest = Some(t.pos);
        x.state = state;
    }
    // The sound at 9 ticks draws nothing.
    if ticks == TARGET_INTERACTION_TIME {
        if let [p] = c[..]
            && sim.chest_users(p).contains(&me)
        {
            sim.chest_stop_open(p, me);
        }
        ext_mut(sim, me).opened_chest = None;
    }
}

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

fn update_weathering(sim: &mut Sim, i: usize) {
    let next = ext(sim, i).next_weathering_tick;
    if next == IGNORE_WEATHERING_TICK {
        return;
    }
    let time = sim.game_time() as i64;
    if next == UNSET_WEATHERING_TICK {
        // RANDOM: weathering draws from the level's generator.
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
            next + sim.random.next_int_between(WEATHERING_TICK_FROM, WEATHERING_TICK_TO) as i64
        };
        let x = ext_mut(sim, i);
        x.weather = new;
        x.next_weathering_tick = next;
    }
    // `canTurnToStatue`. RANDOM: this draws only when the block it stands in is air.
    if fully && sim.is_air(sim.get(sim.entities[i].block_pos())) && sim.random.next_float() <= TURN_TO_STATUE_CHANCE {
        turn_to_statue(sim, i);
    }
}

fn turn_to_statue(sim: &mut Sim, i: usize) {
    let pos = sim.entities[i].block_pos();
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
    // `createStatue`: a golem without a name clears the name of the statue.
    let name = sim.entities[i].rest.get("CustomName").cloned();
    sim.set_be_name(pos, name);
    drop_preserved_equipment(sim, i);
    if sim.rule_on("entity_drops", true) {
        sim.drop_leash(i);
    } else {
        sim.remove_leash(i);
    }
    sim.remove_entity(i);
    // The statue sound has a fixed pitch, so nothing is drawn.
}

/// `Mob.dropPreservedEquipment`: a drop chance above 1 marks a piece that is sure to drop.
pub(crate) fn drop_preserved_equipment(sim: &mut Sim, i: usize) {
    for slot in Slot::ALL {
        let Some(st) = sim.living(i).item(slot).cloned() else { continue };
        if sim.mob(i).drop_chances[slot as usize] > 1.0 {
            sim.mob_set_item_slot(i, slot, None);
            sim.mob_spawn_at_location(i, st, 0.0);
        }
    }
}

#[derive(Debug)]
pub struct CopperGolem;

impl MobKind for CopperGolem {
    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(CopperGolemExt::default()))
    }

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
        let rest = sim.entities[i].random.next_int_range(60, 100);
        sim.brain_mut(i).set(Memory::TransportItemsCooldownTicks, MemoryValue::Int(rest));
    }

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

    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        sim.brain_tick(i);
        if !sim.is_living(i) || sim.brain_of(i).is_none() {
            return;
        }
        sim.brain_mut(i).set_active_activity_to_first_valid(&[Activity::Idle]);
    }

    fn tick_post(&self, sim: &mut Sim, i: usize) {
        if sim.entities[i].alive {
            update_weathering(sim, i);
        }
    }

    /// `AbstractGolem.getAmbientSoundInterval`.
    fn ambient_sound_interval(&self, _sim: &Sim, _i: usize) -> i32 {
        120
    }

    fn has_ambient_sound(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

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
            return sim.player_shears_mob(i, player, hand);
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
            sim.player_hurt_held(player, hand, 1);
            return true;
        }
        if axe && ext(sim, i).weather != 0 {
            let x = ext_mut(sim, i);
            x.next_weathering_tick = UNSET_WEATHERING_TICK;
            x.weather -= 1;
            sim.player_hurt_held(player, hand, 1);
            return true;
        }
        false
    }

    /// The flower on the antenna is in the saddle slot.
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

    /// What it carries drops even when mobs drop no loot.
    fn drop_equipment(&self, sim: &mut Sim, i: usize) {
        drop_preserved_equipment(sim, i);
    }

    fn after_actually_hurt(&self, sim: &mut Sim, i: usize, _src: &DamageSource, _damage: f32) {
        ext_mut(sim, i).state = CopperGolemState::Idle;
    }

    /// Each bolt scrapes a stage off only once.
    fn thunder_hit(&self, sim: &mut Sim, i: usize, bolt: u64) -> bool {
        sim.thunder_hit(i);
        if !sim.entities[i].alive || ext(sim, i).last_bolt == Some(bolt) {
            return true;
        }
        let x = ext_mut(sim, i);
        x.last_bolt = Some(bolt);
        if x.weather != 0 && x.next_weathering_tick != IGNORE_WEATHERING_TICK {
            x.next_weathering_tick = UNSET_WEATHERING_TICK;
            x.weather -= 1;
        }
        true
    }
}

fn ready_for_shearing(sim: &Sim, i: usize) -> bool {
    sim.living(i).item(Slot::Saddle).is_some_and(|s| item_in_tag(sim, s, "minecraft:shearable_from_copper_golem"))
}

impl Sim {
    /// `CarvedPumpkinBlock.getWeatherStateFromPattern`: a waxed block counts as its unwaxed one.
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

    pub(crate) fn copper_golem_spawn(&mut self, uid: u64, weather: usize) {
        if let Some(i) = self.index_of(uid)
            && let Some(x) = self.mob_ext_mut::<CopperGolemExt>(i)
        {
            x.weather = weather;
        }
        // The spawn sound has a fixed pitch, so nothing is drawn.
    }

    /// `CopperGolemStatueBlockEntity.removeStatue`, with the part of the block's `useItemOn` for an
    /// axe.
    pub(crate) fn statue_to_copper_golem(&mut self, pos: Pos, s: StateId) {
        let name = match self.be_tag(pos, "components") {
            Some(rdk_core::nbt::Nbt::Compound(m)) => m.get("minecraft:custom_name").cloned(),
            _ => None,
        };
        let facing = self.p.dir(s, crate::blocks::P::Facing);
        let yrot = y_rot_of(facing);
        let mut opts = crate::mob::MobOptions { reason: None, ..Default::default() };
        opts.living.y_rot = Some(yrot);
        let at = [pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5];
        if let Some(i) = self.summon_mob("minecraft:copper_golem", at, &opts).and_then(|u| self.index_of(u)) {
            let l = self.living_mut(i);
            l.y_head_rot = yrot;
            l.y_body_rot = yrot;
            if let Some(name) = &name {
                self.mob_set_custom_name(i, name);
            }
        }
        self.remove_block(pos, false);
    }

    /// The weathering as an index into [`WEATHER_STATES`], the state, the chest it holds open, and
    /// whether it is waxed.
    pub fn copper_golem_state(&self, uid: u64) -> Option<(usize, CopperGolemState, Option<Pos>, bool)> {
        let i = self.index_of(uid)?;
        let x = self.mob_ext::<CopperGolemExt>(i)?;
        Some((x.weather, x.state, x.opened_chest, x.next_weathering_tick == IGNORE_WEATHERING_TICK))
    }
}

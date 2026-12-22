//! Nether portals, as `PortalShape`: the frame found around a spot, the portal blocks a fire lit
//! inside an empty frame becomes, and a portal block going out when its frame is no longer whole.
//! Also entities taking portals, as `Entity.setAsInsidePortal` and `handlePortal` with
//! `PortalProcessor`, and end gateways, as `TheEndGatewayBlockEntity`. Among the
//! levels of a server ([`levels`](crate::levels)) they come out in another: see
//! [`travel`](crate::travel). An entity that goes to a dimension a [`Sim`] on its own does not hold
//! leaves it, and [`Sim::take_departed`] tells where to.

use crate::{Dimension, Sim};
use crate::entity::EntityKind;
use crate::level::flag;
use crate::projectile::Throwable;
use crate::spawner::nbt_f64;
use crate::world::{self, Data};
use rdk_core::data::StateId;
use rdk_core::nbt::Nbt;
use rdk_core::{Axis, Dir, Pos};

/// `PortalShape`.
pub(crate) struct Shape {
    axis: Axis,
    portal_blocks: i32,
    right: Dir,
    bottom_left: Pos,
    width: i32,
    height: i32,
}

impl Shape {
    pub(crate) fn valid(&self) -> bool {
        (2..=21).contains(&self.width) && (3..=21).contains(&self.height)
    }

    pub(crate) fn complete(&self) -> bool {
        self.valid() && self.portal_blocks == self.width * self.height
    }
}

fn offset(p: Pos, d: Dir, n: i32) -> Pos {
    let v = Pos::new(0, 0, 0).offset(d);
    Pos::new(p.x + v.x * n, p.y + v.y * n, p.z + v.z * n)
}

/// `TeleportTransition` without a movement of its own: `keeps` and the like are the `Relative`s,
/// by which a part is added to what the entity has.
#[derive(Clone, Debug)]
pub(crate) struct Transition {
    pub(crate) pos: [f64; 3],
    pub(crate) y_rot: f32,
    pub(crate) x_rot: f32,
    pub(crate) keeps: [bool; 3],
    pub(crate) keeps_y_rot: bool,
    pub(crate) keeps_x_rot: bool,
    /// Which parts of the movement stay.
    pub(crate) keeps_delta: [bool; 3],
    /// `ROTATE_DELTA`: whether the movement turns as the entity does.
    pub(crate) turns_delta: bool,
    pub(crate) ticket: Ticket,
}

/// The part of `PostTeleportTransition` that places a portal ticket, for each that is moved, the
/// passengers too.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Ticket {
    None,
    /// `TeleportTransition.PLACE_PORTAL_TICKET`: where the entity comes out.
    AtEntity,
    At(Pos),
}

impl Sim {
    fn frame(&self, s: StateId) -> bool {
        self.p.info(s).has_tag("minecraft:nether_portal_frame")
    }

    /// `PortalShape.isEmpty`.
    fn portal_empty(&self, s: StateId) -> bool {
        let info = self.p.info(s);
        self.is_air(s) || info.has_tag("minecraft:fire") || info.id == "minecraft:nether_portal"
    }

    fn edge_above_frame(&self, pos: Pos, d: Dir) -> i32 {
        for w in 0..=21 {
            let at = offset(pos, d, w);
            let s = self.get(at);
            if !self.portal_empty(s) {
                return if self.frame(s) { w } else { 0 };
            }
            if !self.frame(self.get(at.below())) {
                break;
            }
        }
        0
    }

    /// `PortalShape.findAnyShape`.
    pub(crate) fn find_portal_shape(&self, pos: Pos, axis: Axis) -> Shape {
        let right = if axis == Axis::X { Dir::West } else { Dir::South };
        let none = |bottom_left| Shape { axis, portal_blocks: 0, right, bottom_left, width: 0, height: 0 };
        // `calculateBottomLeft`.
        let min_y = (self.min_y()).max(pos.y - 21);
        let mut p = pos;
        while p.y > min_y && self.portal_empty(self.get(p.below())) {
            p = p.below();
        }
        let edge = self.edge_above_frame(p, right.opposite()) - 1;
        if edge < 0 {
            return none(pos);
        }
        let bottom_left = offset(p, right.opposite(), edge);
        let width = self.edge_above_frame(bottom_left, right);
        if !(2..=21).contains(&width) {
            return none(bottom_left);
        }
        // `getDistanceUntilTop`, counting the portal blocks inside.
        let mut count = 0;
        let mut height = 21;
        'rows: for h in 0..21 {
            let row = offset(bottom_left, Dir::Up, h);
            if !self.frame(self.get(offset(row, right, -1))) || !self.frame(self.get(offset(row, right, width))) {
                height = h;
                break;
            }
            for i in 0..width {
                let s = self.get(offset(row, right, i));
                if !self.portal_empty(s) {
                    height = h;
                    break 'rows;
                }
                if self.p.info(s).id == "minecraft:nether_portal" {
                    count += 1;
                }
            }
        }
        let top = (0..width).all(|i| self.frame(self.get(offset(offset(bottom_left, Dir::Up, height), right, i))));
        let height = if (3..=21).contains(&height) && top { height } else { 0 };
        Shape { axis, portal_blocks: count, right, bottom_left, width, height }
    }

    /// `PortalShape.findEmptyPortalShape`: the preferred axis first, then the other.
    pub(crate) fn find_empty_portal(&self, pos: Pos, preferred: Axis) -> Option<Shape> {
        let other = if preferred == Axis::X { Axis::Z } else { Axis::X };
        [preferred, other].into_iter().map(|a| self.find_portal_shape(pos, a)).find(|s| s.valid() && s.portal_blocks == 0)
    }

    /// `PortalShape.createPortalBlocks`.
    pub(crate) fn create_portal_blocks(&mut self, shape: &Shape) {
        let Some(b) = self.p.data.block_index("minecraft:nether_portal") else { return };
        let axis = if shape.axis == Axis::X { "x" } else { "z" };
        let portal = self.p.data.with(self.p.default_of(b), "axis", axis);
        // `BlockPos.betweenClosed` runs x fastest, then y, then z.
        let a = shape.bottom_left;
        let c = offset(offset(a, Dir::Up, shape.height - 1), shape.right, shape.width - 1);
        for z in a.z.min(c.z)..=a.z.max(c.z) {
            for y in a.y.min(c.y)..=a.y.max(c.y) {
                for x in a.x.min(c.x)..=a.x.max(c.x) {
                    self.set_block(Pos::new(x, y, z), portal, flag::CLIENTS | flag::KNOWN_SHAPE);
                }
            }
        }
    }

    /// `NetherPortalBlock.updateShape`: out when a frame side or a portal neighbour on its own
    /// plane goes and the frame is no longer whole.
    pub(crate) fn portal_update_shape(&self, s: StateId, pos: Pos, dir: Dir, ns: StateId) -> StateId {
        let axis = if self.p.data.get(s, "axis") == Some("z") { Axis::Z } else { Axis::X };
        let wrong = axis != dir.axis() && dir.axis() != Axis::Y;
        if !wrong && !self.is(ns, self.block(s)) && !self.find_portal_shape(pos, axis).complete() { self.air() } else { s }
    }
}

/// The block an entity is taking as a portal, which `PortalProcessor.isSamePortal` compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Portal {
    Nether,
    End,
    Gateway,
}

/// An entity that went to another dimension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Departure {
    pub uid: u64,
    /// Game ticks run before the one it left in.
    pub tick: u64,
    pub to: Dimension,
    /// Where it comes out: for the Nether and back the spot by which a portal is looked for or
    /// made, for the End its spawn point, and `None` for the world's spawn.
    pub near: Option<Pos>,
}

/// `PortalProcessor`.
#[derive(Clone, Debug)]
pub(crate) struct Process {
    portal: Portal,
    entry: Pos,
    time: i32,
    inside: bool,
}

/// `TheEndGatewayBlockEntity.COOLDOWN_TIME`.
const GATEWAY_COOLDOWN: i32 = 40;

impl Sim {
    /// `Entity.canUsePortal(false)` and its overrides, including `ThrowableProjectile`,
    /// which can take a portal even while riding.
    pub(crate) fn can_use_portal(&self, i: usize) -> bool {
        self.may_use_portal(i, false)
    }

    /// `Entity.canUsePortal(ignorePassenger)`.
    pub(crate) fn may_use_portal(&self, i: usize, ignore_passenger: bool) -> bool {
        let e = &self.entities[i];
        match &e.kind {
            EntityKind::Thrown { .. } => true,
            EntityKind::FishingBobber(_) => false,
            _ if e.vehicle.is_some() && !ignore_passenger || !self.entity_is_alive(i) => false,
            EntityKind::Living(_) if self.is_sleeping(i) => false,
            EntityKind::Living(l) => match l.id.as_str() {
                "minecraft:ender_dragon" | "minecraft:wither" => false,
                "minecraft:creaking" => !self.is_mob(i) || self.mob_kind(i).path_home(self, i).is_none(),
                _ => true,
            },
            _ => true,
        }
    }

    /// `getDimensionChangingDelay`: 2 for a projectile, 10 for a minecart or boat
    /// (`VehicleEntity`) or a player, and 300 for the rest unless a player rides first on it.
    pub(crate) fn dimension_changing_delay(&self, i: usize) -> i32 {
        match self.entities[i].kind {
            EntityKind::Arrow { .. }
            | EntityKind::Thrown { .. }
            | EntityKind::SmallFireball { .. }
            | EntityKind::WindCharge { .. }
            | EntityKind::Firework { .. }
            | EntityKind::LargeFireball { .. }
            | EntityKind::DragonFireball { .. }
            | EntityKind::WitherSkull { .. }
            | EntityKind::ShulkerBullet(_)
            | EntityKind::LlamaSpit
            | EntityKind::FishingBobber(_) => 2,
            EntityKind::Minecart(_) | EntityKind::Boat(_) => 10,
            _ if self.is_player(i) => 10,
            _ => {
                let first = self.entities[i].passengers.first().and_then(|&u| self.index_of(u));
                if first.is_some_and(|p| self.is_player(p)) { 10 } else { 300 }
            }
        }
    }

    /// `Portal.getPortalTransitionTime`: a player waits in a Nether portal as long as a game
    /// rule says, by whether it is invulnerable (creative or spectator); everything else goes
    /// at once.
    fn portal_transition_time(&self, i: usize, portal: Portal) -> i32 {
        if portal != Portal::Nether || !self.is_player(i) {
            return 0;
        }
        let invulnerable = self.is_creative(i) || self.is_spectator(i);
        let rule = if invulnerable { "players_nether_portal_creative_delay" } else { "players_nether_portal_default_delay" };
        let default = if invulnerable { 0 } else { 80 };
        let v = self.game_rule(rule).and_then(|v| v.parse::<i32>().ok()).unwrap_or(default);
        v.max(0)
    }

    /// `Entity.setAsInsidePortal`.
    pub(crate) fn set_as_inside_portal(&mut self, i: usize, portal: Portal, pos: Pos) {
        if self.entities[i].portal_cooldown > 0 {
            self.entities[i].portal_cooldown = self.dimension_changing_delay(i);
            return;
        }
        match &mut self.entities[i].portal {
            Some(p) if p.portal == portal => {
                if !p.inside {
                    p.entry = pos;
                    p.inside = true;
                }
            }
            slot => *slot = Some(Process { portal, entry: pos, time: 0, inside: true }),
        }
    }

    /// Whether the entity was put in a portal this tick, which an arrow checks between its steps.
    pub(crate) fn inside_portal_this_tick(&self, i: usize) -> bool {
        self.entities[i].portal.as_ref().is_some_and(|p| p.inside)
    }

    /// `Entity.handlePortal`. Returns the index the entity goes on with, which changes only for a
    /// player that crossed to another level: see [`Sim::go_through_portal`].
    pub(crate) fn handle_portal(&mut self, i: usize) -> usize {
        if self.entities[i].portal_cooldown > 0 {
            self.entities[i].portal_cooldown -= 1;
        }
        let Some(process) = &self.entities[i].portal else { return i };
        let wait = self.portal_transition_time(i, process.portal);
        let allowed = self.can_use_portal(i);
        let Some(p) = self.entities[i].portal.as_mut() else { return i };
        // `PortalProcessor.processPortalTeleportation`.
        let go = if !p.inside {
            p.time = (p.time - 4).max(0);
            false
        } else {
            p.inside = false;
            allowed && {
                let t = p.time;
                p.time += 1;
                t >= wait
            }
        };
        if go {
            let (portal, entry) = (p.portal, p.entry);
            self.entities[i].portal_cooldown = self.dimension_changing_delay(i);
            if portal != Portal::Gateway && self.has_other_levels() {
                return self.go_through_portal(i, portal, entry);
            }
            self.portal_destination(i, portal, entry);
        } else if p.time <= 0 {
            self.entities[i].portal = None;
        }
        i
    }

    /// `Portal.getPortalDestination` and `teleportToPortalDestination`. A Nether portal joins the
    /// Nether and the overworld, from the End too; an End portal leads to the End, and from it to
    /// the world's spawn.
    fn portal_destination(&mut self, i: usize, portal: Portal, entry: Pos) {
        let here = self.dimension();
        match portal {
            Portal::Nether => {
                let to = if here == Dimension::TheNether { Dimension::Overworld } else { Dimension::TheNether };
                // `ServerLevel.isAllowedToEnterPortal`.
                if to == Dimension::TheNether && !self.rule_on("allow_entering_nether_using_portals", true) {
                    return;
                }
                // `DimensionType.getTeleportationScale`, then the other level's own border,
                // taken to be the default one.
                let scale = here.kind().coordinate_scale / to.kind().coordinate_scale;
                let [x, y, z] = self.entities[i].pos;
                let near = crate::border::WorldBorder::default().clamp_to_block([x * scale, y, z * scale]);
                self.leave_dimension(i, to, Some(near));
            }
            Portal::End if here == Dimension::TheEnd => self.leave_dimension(i, Dimension::Overworld, None),
            // `ServerLevel.END_SPAWN_POINT`.
            Portal::End => self.leave_dimension(i, Dimension::TheEnd, Some(Pos::new(100, 50, 0))),
            Portal::Gateway => {
                let Some(exit) = self.gateway_exit(entry) else {
                    // `findOrCreateValidTeleportPos` looks for land 1024 blocks out.
                    if here == Dimension::TheEnd && self.be_tag(entry, "exit_portal").is_none() {
                        let at = self.entities[i].block_pos();
                        self.note(at, "a gateway without an exit makes one in the outer End, which is not simulated");
                    }
                    return;
                };
                if !self.entities[i].alive {
                    return;
                }
                // `EndGatewayBlock.getPortalDestination` keeps motion and rotation except for a pearl.
                let pearl = matches!(self.entities[i].kind, EntityKind::Thrown { what: Throwable::EnderPearl, .. });
                let to = [exit.x as f64 + 0.5, exit.y as f64, exit.z as f64 + 0.5];
                let to = Transition {
                    pos: to,
                    y_rot: 0.0,
                    x_rot: 0.0,
                    keeps: [false; 3],
                    keeps_y_rot: true,
                    keeps_x_rot: true,
                    keeps_delta: [!pearl; 3],
                    turns_delta: !pearl,
                    ticket: Ticket::AtEntity,
                };
                self.teleport(i, &to, false);
            }
        }
    }

    /// `Entity.teleport` to another dimension, with everything that rides: they leave the
    /// simulated world without what `remove` does to the dead and discarded.
    fn leave_dimension(&mut self, i: usize, to: Dimension, near: Option<Pos>) {
        let at = self.entities[i].block_pos();
        if self.dimension() == Dimension::TheEnd && to == Dimension::Overworld {
            // `Entity.canTeleport`: no rider may be a player yet to see the credits.
            let riders = self.entities[i].passengers.clone();
            if riders.iter().any(|&u| self.index_of(u).is_some_and(|j| self.is_player(j))) {
                self.note(at, "a player who has not seen the credits keeps what it rides in the End");
                return;
            }
            // `ThrownEnderpearl.canTeleport`: nor may its thrower be.
            if matches!(self.entities[i].kind, EntityKind::Thrown { what: Throwable::EnderPearl, .. })
                && self.projectile_owner(i).is_some_and(|j| self.is_player(j))
            {
                self.note(at, "a player who has not seen the credits keeps its ender pearl in the End");
                return;
            }
        }
        let what = match to {
            Dimension::Overworld => "the overworld",
            Dimension::TheNether => "the Nether",
            Dimension::TheEnd => "the End",
        };
        self.note(at, format!("an entity goes to {what} through a portal and leaves the simulated world"));
        self.entity_stop_riding(i);
        self.leave_with_passengers(i, to, near);
    }

    fn leave_with_passengers(&mut self, i: usize, to: Dimension, near: Option<Pos>) {
        for uid in self.entities[i].passengers.clone() {
            if let Some(j) = self.index_of(uid) {
                self.entity_stop_riding(j);
                self.leave_with_passengers(j, to, near);
            }
        }
        let e = &mut self.entities[i];
        e.alive = false;
        self.departed.push(Departure { uid: e.uid, tick: self.ran, to, near });
    }

    /// Whether entity `i` left for or from the End in this tick.
    pub(crate) fn went_through_the_end(&self, i: usize) -> bool {
        let (uid, tick) = (self.entities[i].uid, self.ran);
        let end = Dimension::TheEnd;
        let here = self.dimension() == end;
        if let Some(to) = self.entities[i].moved_to {
            return here || to == end;
        }
        self.departed.iter().rev().any(|d| d.uid == uid && d.tick == tick && (here || d.to == end))
    }

    /// The entities that left through portals since the last call, riders before what they rode.
    pub fn take_departed(&mut self) -> Vec<Departure> {
        std::mem::take(&mut self.departed)
    }

    /// `EndPortalBlock.entityInside`: a player in the End who has not seen the credits
    /// ([`PlayerState::seen_credits`](crate::PlayerState)) sees them and is gone (`ServerPlayer.showEndCredits`).
    pub(crate) fn end_portal_shows_credits(&mut self, i: usize) -> bool {
        if self.dimension() != Dimension::TheEnd || !self.player_state(i).is_some_and(|p| !p.seen_credits) {
            return false;
        }
        let at = self.entities[i].block_pos();
        self.note(at, "a player sees the credits and leaves the simulated world");
        self.entity_stop_riding(i);
        self.remove_entity(i);
        true
    }

    /// `TheEndGatewayBlockEntity.getPortalPosition`. A missing exit, which the End
    /// makes, is not made here.
    fn gateway_exit(&self, pos: Pos) -> Option<Pos> {
        if !matches!(self.bes.get(pos)?.data, Data::Gateway { .. }) {
            return None;
        }
        // `BlockPos.CODEC` reads a stream of three numbers, normally an int array.
        let exit = match self.be_tag(pos, "exit_portal")? {
            Nbt::IntArray(a) if a.len() == 3 => Pos::new(a[0], a[1], a[2]),
            Nbt::ByteArray(a) if a.len() == 3 => Pos::new(a[0] as i32, a[1] as i32, a[2] as i32),
            Nbt::LongArray(a) if a.len() == 3 => Pos::new(a[0] as i32, a[1] as i32, a[2] as i32),
            Nbt::List(a) if a.len() == 3 => {
                Pos::new(nbt_f64(&a[0])? as i32, nbt_f64(&a[1])? as i32, nbt_f64(&a[2])? as i32)
            }
            _ => return None,
        };
        if !world::in_spawnable_bounds(exit) {
            return None;
        }
        let exact = self.be_tag(pos, "ExactTeleport").as_ref().and_then(nbt_f64);
        let exact = exact.is_some_and(|v| v.floor() as i32 as i8 != 0);
        Some(if exact { exit } else { self.gateway_landing(exit) })
    }

    /// `TheEndGatewayBlockEntity.findExitPosition` and `findTallestBlock`: the first highest
    /// full block other than bedrock, excluding the exit column and the world's bottom layer.
    fn gateway_landing(&self, exit: Pos) -> Pos {
        let mut tallest = None;
        for x in exit.x - 5..=exit.x + 5 {
            for z in exit.z - 5..=exit.z + 5 {
                if (x, z) == (exit.x, exit.z) {
                    continue;
                }
                let floor = tallest.map_or(self.min_y(), |p: Pos| p.y);
                for y in (floor + 1..self.heightmap_world_surface(x, z)).rev() {
                    let at = Pos::new(x, y, z);
                    let s = self.get(at);
                    if self.full_collision_at(at) && self.p.info(s).id != "minecraft:bedrock" {
                        tallest = Some(at);
                        break;
                    }
                }
            }
        }
        tallest.unwrap_or_else(|| exit.offset_n(Dir::Up, 2)).above()
    }

    /// `Entity.teleport` within the dimension, or `ServerPlayer.teleport`. Passengers go first and
    /// keep their offsets.
    pub(crate) fn teleport(&mut self, i: usize, to: &Transition, as_passenger: bool) {
        if self.is_mob(i) {
            // `AbstractVillager.teleport` ends a trade.
            self.mob_kind(i).clear_trading_player(self, i);
        }
        if !as_passenger {
            if self.is_player(i) {
                self.remove_vehicle(i);
            } else {
                self.entity_stop_riding(i);
            }
        }
        // `teleportSameDimension`: a player's passengers stay as they are.
        let (pos, yaw, pitch) = (self.entities[i].pos, self.entity_y_rot(i), self.entity_rot(i).1);
        let riders = if self.is_player(i) { Vec::new() } else { self.entities[i].passengers.clone() };
        for uid in riders {
            let Some(p) = self.index_of(uid) else { continue };
            let seat = self.passenger_transition(i, p, to);
            self.teleport(p, &seat, true);
        }
        // `PositionMoveRotation.of`: what stays of the movement is of `getKnownMovement`.
        let from = crate::travel::Stance { pos, vel: self.known_movement(i), y_rot: yaw, x_rot: pitch };
        self.set_stance(i, &from, to);
        self.place_ticket_after(i, to);
        let e = &mut self.entities[i];
        // `PrimedTnt.teleport` and `ItemEntity.teleport` each act after the move.
        match &e.kind {
            EntityKind::PrimedTnt { .. } => e.used_portal = true,
            EntityKind::Item { .. } => self.merge_with_neighbours(i),
            _ => {}
        }
    }

    /// What `postTeleportTransition` does for the chunks around entity `i`, which was just moved.
    pub(crate) fn place_ticket_after(&mut self, i: usize, to: &Transition) {
        match to.ticket {
            Ticket::None => {}
            Ticket::AtEntity => self.place_portal_ticket(self.entities[i].block_pos()),
            Ticket::At(pos) => self.place_portal_ticket(pos),
        }
    }

    /// `Entity.calculatePassengerTransition` for `p`, which rides `v` or just did.
    pub(crate) fn passenger_transition(&self, v: usize, p: usize, to: &Transition) -> Transition {
        let (at, seat) = (self.entities[v].pos, self.entities[p].pos);
        let ((yaw, pitch), (y_rot, x_rot)) =
            ((self.entity_y_rot(v), self.entity_rot(v).1), (self.entity_y_rot(p), self.entity_rot(p).1));
        Transition {
            pos: std::array::from_fn(|k| to.pos[k] + if to.keeps[k] { 0.0 } else { seat[k] - at[k] }),
            y_rot: to.y_rot + if to.keeps_y_rot { 0.0 } else { y_rot - yaw },
            x_rot: to.x_rot + if to.keeps_x_rot { 0.0 } else { x_rot - pitch },
            ..*to
        }
    }

    /// `Entity.teleportSetPosition` with `PositionMoveRotation.calculateAbsolute`, for an entity
    /// that stood as `from` tells.
    pub(crate) fn set_stance(&mut self, i: usize, from: &crate::travel::Stance, to: &Transition) {
        let at = std::array::from_fn(|k| if to.keeps[k] { from.pos[k] + to.pos[k] } else { 0.0 + to.pos[k] });
        if matches!(self.entities[i].kind, EntityKind::Attached(_)) {
            self.attached_set_pos(i, at);
        } else {
            self.set_entity_pos(i, at);
        }
        let y_rot = if to.keeps_y_rot { from.y_rot + to.y_rot } else { to.y_rot };
        let x_rot = if to.keeps_x_rot { from.x_rot + to.x_rot } else { to.x_rot }.clamp(-90.0, 90.0);
        self.turn_with_head(i, y_rot, x_rot);
        let e = &mut self.entities[i];
        e.old_pos = e.pos;
        e.vel = crate::travel::turned_delta(from, to, y_rot, x_rot);
        // Movement starts at the new place, not through the intervening blocks.
        e.moves.clear();
    }

    /// `setYRot`, `setYHeadRot`, `setXRot` and `setOldRot`: the body does not turn.
    pub(crate) fn turn_with_head(&mut self, i: usize, y_rot: f32, x_rot: f32) {
        let is_mob = self.is_mob(i);
        if is_mob {
            self.mob_set_y_head_rot(i, y_rot);
        }
        match &mut self.entities[i].kind {
            EntityKind::Living(l) => {
                (l.y_rot, l.y_rot_o) = (y_rot, y_rot);
                (l.x_rot, l.x_rot_o) = (x_rot, x_rot);
                if !is_mob {
                    l.y_head_rot = y_rot;
                }
                // `ArmorStand.setYHeadRot`.
                if l.armor_stand.is_some() {
                    (l.y_head_rot_o, l.y_body_rot_o) = (y_rot, y_rot);
                }
            }
            _ => self.set_entity_rot(i, y_rot, x_rot),
        }
    }

    fn gateway_cooldown(&self, pos: Pos) -> Option<i32> {
        match self.bes.get(pos).map(|b| &b.data) {
            Some(Data::Gateway { cooldown }) => Some(*cooldown),
            _ => None,
        }
    }

    fn set_gateway_cooldown(&mut self, pos: Pos, v: i32) {
        if let Some(Data::Gateway { cooldown }) = self.bes.get_mut(pos).map(|b| &mut b.data) {
            *cooldown = v;
        }
    }

    /// `EndGatewayBlock.entityInside`: a gateway not cooling down takes the entity and cools down.
    pub(crate) fn gateway_entity_inside(&mut self, i: usize, pos: Pos) {
        if self.can_use_portal(i) && self.gateway_cooldown(pos).is_some_and(|c| c <= 0) {
            self.set_as_inside_portal(i, Portal::Gateway, pos);
            self.gateway_trigger_cooldown(pos);
        }
    }

    /// `TheEndGatewayBlockEntity.triggerCooldown`.
    fn gateway_trigger_cooldown(&mut self, pos: Pos) {
        self.set_gateway_cooldown(pos, GATEWAY_COOLDOWN);
        let b = self.block(self.get(pos));
        self.block_event(pos, b, 1, 0);
        self.block_entity_changed(pos);
    }

    /// `TheEndGatewayBlockEntity.triggerEvent`: event 1 starts the cooldown.
    pub(crate) fn gateway_event(&mut self, pos: Pos, a: i32) -> bool {
        if a != 1 {
            return false;
        }
        self.set_gateway_cooldown(pos, GATEWAY_COOLDOWN);
        true
    }

    /// `TheEndGatewayBlockEntity.portalTick`: it ages, cools down, and every 2400 ticks of age
    /// beams again, which starts a cooldown; comparators hear when it stops spawning or cooling.
    pub(crate) fn gateway_tick(&mut self, pos: Pos) {
        let Some(cooldown) = self.gateway_cooldown(pos) else { return };
        let age = match self.be_tag(pos, "Age") {
            Some(Nbt::Long(n)) => n,
            Some(Nbt::Double(n)) => n.floor() as i64,
            Some(ref n) => nbt_f64(n).unwrap_or_default() as i64,
            _ => 0,
        };
        let spawning = age < 200;
        let cooling = cooldown > 0;
        let age = age.wrapping_add(1);
        self.set_be_tag(pos, "Age", Some(Nbt::Long(age)));
        if cooling {
            self.set_gateway_cooldown(pos, cooldown - 1);
        } else if age % 2400 == 0 {
            self.gateway_trigger_cooldown(pos);
        }
        let now_cooling = self.gateway_cooldown(pos).is_some_and(|c| c > 0);
        if spawning != (age < 200) || cooling != now_cooling {
            self.block_entity_changed(pos);
        }
    }
}

//! Nether portals, as `PortalShape`: the frame found around a spot, the portal blocks a fire lit
//! inside an empty frame becomes, and a portal block going out when its frame is no longer whole.
//! Also entities taking portals, as `Entity.setAsInsidePortal` and `handlePortal` with
//! `PortalProcessor`, and end gateways, as `TheEndGatewayBlockEntity`. The simulator holds one
//! dimension, the overworld: an entity that goes to the Nether or the End leaves it.

use crate::Sim;
use crate::entity::EntityKind;
use crate::level::flag;
use crate::world::Data;
use rdk_core::nbt::Nbt;
use rdk_core::data::StateId;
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
        let min_y = (self.p.data.settings.min_y).max(pos.y - 21);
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
    /// `Entity.canUsePortal(false)`: not while riding; a fishing bobber never goes
    /// (`FishingHook.canUsePortal`), nor a creaking bound to a heart.
    pub(crate) fn can_use_portal(&self, i: usize) -> bool {
        self.entities[i].alive
            && self.entities[i].vehicle.is_none()
            && !matches!(self.entities[i].kind, EntityKind::FishingBobber)
            && !(self.is_mob(i) && self.mob_kind(i).path_home(self, i).is_some() && self.living(i).id == "minecraft:creaking")
    }

    /// `getDimensionChangingDelay`: 2 for a projectile, 10 for a minecart or boat
    /// (`VehicleEntity`) or a player, and 300 for the rest unless a player rides first on it.
    fn dimension_changing_delay(&self, i: usize) -> i32 {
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
            | EntityKind::FishingBobber => 2,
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
        let v = self.p.data.settings.game_rule(rule).and_then(|v| v.parse::<i32>().ok()).unwrap_or(default);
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

    /// `Entity.handlePortal`.
    pub(crate) fn handle_portal(&mut self, i: usize) {
        if self.entities[i].portal_cooldown > 0 {
            self.entities[i].portal_cooldown -= 1;
        }
        let allowed = self.can_use_portal(i);
        let wait = self.entities[i].portal.as_ref().map_or(0, |p| self.portal_transition_time(i, p.portal));
        let Some(p) = self.entities[i].portal.as_mut() else { return };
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
            self.portal_destination(i, portal, entry);
        } else if p.time <= 0 {
            self.entities[i].portal = None;
        }
    }

    /// `Portal.getPortalDestination` and `teleportToPortalDestination`, from the overworld.
    fn portal_destination(&mut self, i: usize, portal: Portal, entry: Pos) {
        let at = self.entities[i].block_pos();
        match portal {
            Portal::Nether => {
                // `ServerLevel.isAllowedToEnterPortal`.
                if !self.rule_on("allow_entering_nether_using_portals", true) {
                    return;
                }
                self.remove_entity(i);
                self.note(at, "an entity goes to the Nether through a portal and leaves the simulated world");
            }
            Portal::End => {
                self.remove_entity(i);
                self.note(at, "an entity goes to the End through a portal and leaves the simulated world");
            }
            Portal::Gateway => {
                if !matches!(self.bes.get(entry).map(|b| &b.data), Some(Data::Gateway { .. })) {
                    return;
                }
                // `getPortalPosition`: outside the End a gateway with no exit sends nowhere.
                let Some(exit) = self.gateway_exit(entry) else { return };
                let exact = matches!(self.be_tag(entry, "ExactTeleport"), Some(Nbt::Byte(b)) if b != 0);
                let what = if exact {
                    format!("an end gateway teleports an entity to {exit}, which the simulator does not copy")
                } else {
                    format!(
                        "an end gateway teleports an entity onto the tallest block near {exit}, which the simulator does not copy"
                    )
                };
                self.note(at, what);
            }
        }
    }

    /// The gateway's `exit_portal`, when it is within the spawnable bounds.
    fn gateway_exit(&self, pos: Pos) -> Option<Pos> {
        let Some(Nbt::IntArray(a)) = self.be_tag(pos, "exit_portal") else { return None };
        let v: Vec<i32> = a.iter().copied().collect();
        let [x, y, z] = v[..] else { return None };
        // `Level.isInSpawnableBounds`.
        let ok = (-30_000_000..30_000_000).contains(&x)
            && (-30_000_000..30_000_000).contains(&z)
            && (-20_000_000..20_000_000).contains(&y);
        ok.then(|| Pos::new(x, y, z))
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
            _ => 0,
        };
        let spawning = age < 200;
        let cooling = cooldown > 0;
        let age = age + 1;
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

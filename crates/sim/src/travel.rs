//! Entities going from one level of a server to another: the exits of Nether and End portals
//! (`NetherPortalBlock` and `EndPortalBlock.getPortalDestination`, `PortalForcer`,
//! `EndPlatformFeature`), and `Entity.teleport` across dimensions. A [`Sim`] without other levels
//! does not come here: see [`Sim::take_departed`].
//!
//! An entity that crosses is saved, made anew in the other level and loaded, as `restoreFrom` does,
//! under the UUID it had and a new `Entity.getId`. A player is carried over as it is.

use crate::living::look_at_yaw;
use crate::mob::player_sleep::Respawn;
use crate::entity::{CollCtx, Entity, EntityKind};
use crate::level::{UPDATE_LIMIT, flag};
use crate::load::Map;
use crate::placing::{cos, sin};
use crate::poi::{Occupancy, PoiType};
use crate::portal::{Portal, Process, Transition};
use crate::projectile::Throwable;
use crate::{Dimension, Sim};
use rdk_core::data::{StateId, flags};
use rdk_core::nbt::Nbt;
use rdk_core::{Axis, Dir, Pos};

/// `ServerLevel.END_SPAWN_POINT`.
const END_SPAWN_POINT: Pos = Pos::new(100, 50, 0);

/// `BlockUtil.FoundRectangle` in an upright plane.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rectangle {
    min: Pos,
    width: i32,
    height: i32,
}

/// `PositionMoveRotation` of an entity before it goes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Stance {
    pub(crate) pos: [f64; 3],
    pub(crate) vel: [f64; 3],
    pub(crate) y_rot: f32,
    pub(crate) x_rot: f32,
}

/// Where a portal leads: the level, the place, and where the portal ticket goes, if not where the
/// entity comes out.
type Exit = (Dimension, Transition, Option<Pos>);

fn along(p: Pos, axis: Axis) -> i32 {
    if axis == Axis::X { p.x } else { p.z }
}

/// `Vec3.xRot` then `Vec3.yRot`.
fn turn(v: [f64; 3], x_rot: f32, y_rot: f32) -> [f64; 3] {
    let radians = |d: f32| (d as f64).to_radians() as f32 as f64;
    let (c, s) = (cos(radians(x_rot)) as f64, sin(radians(x_rot)) as f64);
    let v = [v[0], v[1] * c + v[2] * s, v[2] * c - v[1] * s];
    let (c, s) = (cos(radians(y_rot)) as f64, sin(radians(y_rot)) as f64);
    [v[0] * c + v[2] * s, v[1], v[2] * c - v[0] * s]
}

/// `BlockUtil.getMaxRectangleLocation`: the first and last column, and the height.
fn max_rectangle(columns: &[i32]) -> (usize, usize, i32) {
    let (mut start, mut end, mut tallest) = (0, 0, 0);
    let mut stack = vec![0];
    for column in 1..=columns.len() {
        let height = columns.get(column).copied().unwrap_or(0);
        while let Some(&top) = stack.last() {
            let stacked = columns[top];
            if height >= stacked {
                stack.push(column);
                break;
            }
            stack.pop();
            let from = stack.last().map_or(0, |&s| s + 1);
            if stacked * (column - from) as i32 > tallest * (end - start) as i32 {
                (start, end, tallest) = (from, column, stacked);
            }
        }
        if stack.is_empty() {
            stack.push(column);
        }
    }
    // The game's last column is one less, which is -1 for none.
    (start, end.max(1) - 1, tallest)
}

impl Sim {
    /// The level where entity `uid` is alive, this one first.
    pub(crate) fn level_of(&self, uid: u64) -> Option<Dimension> {
        std::iter::once(self).chain(self.other_levels()).find(|s| s.index_of(uid).is_some()).map(|s| s.dimension())
    }

    // Where portals lead.

    /// `PortalProcessor.getPortalDestination` and `Entity.teleportToPortalDestination` for a portal
    /// to another level, which makes the way out before it asks whether the entity may go. Returns
    /// the index the entity goes on with: a player's is that in the level it is in now, which is
    /// then the level worked on; anything else stays behind as a removed entity.
    pub(crate) fn go_through_portal(&mut self, i: usize, portal: Portal, entry: Pos) -> usize {
        let exit = match portal {
            Portal::Nether => self.nether_portal_exit(i, entry),
            Portal::End => self.end_portal_exit(i),
            Portal::Gateway => None,
        };
        let Some((to, transition, ticket)) = exit else { return i };
        // `ServerLevel.isAllowedToEnterPortal`.
        if to == Dimension::TheNether && !self.rule_on("allow_entering_nether_using_portals", true) {
            return i;
        }
        if to != self.dimension() && !self.may_change_dimension(i, to) {
            return i;
        }
        let player = self.is_player(i);
        let Some(uid) = self.teleport_to(i, to, &transition, false) else { return i };
        self.in_level(to, |s| {
            if let Some(at) = ticket.or_else(|| s.index_of(uid).map(|j| s.entities[j].block_pos())) {
                s.place_portal_ticket(at);
            }
        });
        if player {
            self.enter_level(to);
            return self.index_of(uid).expect("the player that crossed");
        }
        i
    }

    /// `Entity.canTeleport` and `ThrownEnderpearl.canTeleport`: a player yet to see the credits
    /// keeps what it rides and its pearls in the End.
    fn may_change_dimension(&self, i: usize, to: Dimension) -> bool {
        if self.dimension() != Dimension::TheEnd || to != Dimension::Overworld {
            return true;
        }
        let unseen = |s: &Sim, uid: u64| {
            let state = s.index_of(uid).and_then(|j| s.player_state(j));
            state.is_some_and(|p| !p.seen_credits)
        };
        if self.entities[i].passengers.iter().any(|&u| unseen(self, u)) {
            return false;
        }
        let pearl = matches!(self.entities[i].kind, EntityKind::Thrown { what: Throwable::EnderPearl, .. });
        let owner = self.entities[i].owner.filter(|_| pearl);
        !owner.is_some_and(|u| std::iter::once(self).chain(self.other_levels()).any(|s| unseen(s, u)))
    }

    /// `NetherPortalBlock.getPortalDestination`: the portal nearest the place the dimensions' scales
    /// give, or a new one there, and in it the place the entity had in the portal it entered.
    fn nether_portal_exit(&mut self, i: usize, entry: Pos) -> Option<Exit> {
        let here = self.dimension();
        let to = if here == Dimension::TheNether { Dimension::Overworld } else { Dimension::TheNether };
        // `DimensionType.getTeleportationScale`.
        let scale = here.kind().coordinate_scale / to.kind().coordinate_scale;
        let pos = self.entities[i].pos;
        let (w, h) = self.entities[i].size();
        let entry_axis = self.portal_axis(entry);
        let spectator = self.is_spectator(i);
        let (axis, offset) = match entry_axis {
            Some(axis) => {
                let area = self.portal_rectangle(entry, axis);
                let mut offset = relative_position(&area, axis, pos, w, h);
                // `resetForwardDirectionOfRelativePortalPosition`.
                if matches!(self.entities[i].kind, EntityKind::Living(_) | EntityKind::Boat(_) | EntityKind::Minecart(_)) {
                    offset[2] = 0.0;
                }
                (axis, offset)
            }
            None => (Axis::X, [0.5, 0.0, 0.0]),
        };
        let mut ctx = self.coll_ctx(i);
        ctx.who = None;
        let (transition, ticket) = self.in_level(to, |s| {
            let near = s.border.clamp_to_block([pos[0] * scale, pos[1], pos[2] * scale]);
            let (area, ticket) = match s.closest_portal(near, to == Dimension::TheNether) {
                Some(p) => (s.portal_rectangle(p, s.portal_axis(p)?), Some(p)),
                None if spectator => return None,
                None => (s.create_portal(near, entry_axis.unwrap_or(Axis::X))?, None),
            };
            Some((s.portal_transition(&area, axis, offset, (w, h), ctx), ticket))
        })??;
        Some((to, transition, ticket))
    }

    /// `createDimensionTransition`.
    fn portal_transition(&self, area: &Rectangle, from: Axis, offset: [f64; 3], (w, h): (f32, f32), ctx: CollCtx) -> Transition {
        let axis = self.portal_axis(area.min).unwrap_or(Axis::X);
        let (wd, ht) = (w as f64, h as f64);
        let right = wd / 2.0 + (area.width as f64 - wd) * offset[0];
        let up = (area.height as f64 - ht) * offset[1];
        let forward = 0.5 + offset[2];
        let (x, z) = if axis == Axis::X { (right, forward) } else { (forward, right) };
        let at = [area.min.x as f64 + x, area.min.y as f64 + up, area.min.z as f64 + z];
        // `PortalShape.findCollisionFreePosition`. The entity still stands where it was.
        let pos = if w > 4.0 || h > 4.0 {
            at
        } else {
            let half = ht / 2.0;
            let c = [at[0], at[1] + half, at[2]];
            let (r, e) = (wd / 2.0, 1.0e-6);
            let allowed = [c[0] - r - e, c[1] - e, c[2] - r - e, c[0] + r + e, c[1] + 1.0 + e, c[2] + r + e];
            self.free_position(&ctx, &allowed, c, wd, ht, wd).map_or(at, |f| [f[0], f[1] - half, f[2]])
        };
        Transition {
            pos,
            y_rot: if from == axis { 0.0 } else { 90.0 },
            x_rot: 0.0,
            keeps: [false; 3],
            keeps_y_rot: true,
            keeps_x_rot: true,
            keeps_delta: [true; 3],
            turns_delta: true,
        }
    }

    /// `HORIZONTAL_AXIS` of the portal block at `pos`, the only block with that property.
    fn portal_axis(&self, pos: Pos) -> Option<Axis> {
        let s = self.get(pos);
        if self.p.info(s).id != "minecraft:nether_portal" {
            return None;
        }
        Some(if self.p.data.get(s, "axis") == Some("z") { Axis::Z } else { Axis::X })
    }

    /// `BlockUtil.getLargestRectangleAround(center, axis, 21, Y, 21, ...)` over the blocks in the
    /// same state as the one at `center`.
    fn portal_rectangle(&self, center: Pos, axis: Axis) -> Rectangle {
        let state = self.get(center);
        let right = if axis == Axis::X { Dir::East } else { Dir::South };
        let limit = |from: Pos, dir: Dir, most: i32| (1..=most).take_while(|&n| self.get(from.offset_n(dir, n)) == state).count() as i32;
        let (left, more) = (limit(center, right.opposite(), 21), limit(center, right, 21));
        let mut bounds = vec![(0, 0); (left + 1 + more) as usize];
        bounds[left as usize] = (limit(center, Dir::Down, 21), limit(center, Dir::Up, 21));
        let middle = bounds[left as usize].0;
        for n in 1..=left {
            let last = bounds[(left - n + 1) as usize];
            let from = center.offset_n(right.opposite(), n);
            bounds[(left - n) as usize] = (limit(from, Dir::Down, last.0), limit(from, Dir::Up, last.1));
        }
        for n in 1..=more {
            let last = bounds[(left + n - 1) as usize];
            let from = center.offset_n(right, n);
            bounds[(left + n) as usize] = (limit(from, Dir::Down, last.0), limit(from, Dir::Up, last.1));
        }
        let (mut min, mut size) = ((0, 0), (0, 0));
        for low in (0..=middle).rev() {
            let columns: Vec<i32> = bounds
                .iter()
                .map(|&(down, up)| if (middle - down..=middle + up).contains(&low) { middle + up + 1 - low } else { 0 })
                .collect();
            let (first, last, height) = max_rectangle(&columns);
            let width = 1 + last as i32 - first as i32;
            if width * height > size.0 * size.1 {
                (min, size) = ((first as i32, low), (width, height));
            }
        }
        let min = center.offset_n(right, min.0 - left).offset_n(Dir::Up, min.1 - middle);
        Rectangle { min, width: size.0, height: size.1 }
    }

    /// `PortalForcer.findClosestPortalPosition`.
    fn closest_portal(&self, near: Pos, to_nether: bool) -> Option<Pos> {
        let radius = if to_nether { 16 } else { 128 };
        let far = |p: Pos| {
            let d = p - near;
            d.x as f64 * d.x as f64 + d.y as f64 * d.y as f64 + d.z as f64 * d.z as f64
        };
        self.poi
            .in_square(&|k| k == PoiType::NetherPortal, near, radius, Occupancy::Any)
            .into_iter()
            .map(|r| r.pos)
            .filter(|&p| self.border.contains_block(p) && self.portal_axis(p).is_some())
            .min_by(|&a, &b| far(a).total_cmp(&far(b)).then(a.y.cmp(&b.y)))
    }

    /// `PortalForcer.canPortalReplaceBlock`.
    fn portal_replaces(&self, pos: Pos) -> bool {
        let s = self.get(pos);
        self.p.has_flag(s, flags::REPLACEABLE) && !self.p.has_flag(s, flags::FLUID)
    }

    /// `PortalForcer.canHostFrame`.
    fn can_host_frame(&self, origin: Pos, dir: Dir, offset: i32) -> bool {
        let base = origin.offset_n(dir.clockwise(), offset);
        (-1..3).all(|w| {
            (-1..4).all(|h| {
                let at = base.offset_n(dir, w).offset_n(Dir::Up, h);
                if h < 0 { self.p.has_flag(self.get(at), flags::SOLID) } else { self.portal_replaces(at) }
            })
        })
    }

    /// `PortalForcer.createPortal`: the nearest place within 16 columns with room for the frame, with
    /// room on both sides if there is any such, or else a platform in the air.
    fn create_portal(&mut self, origin: Pos, axis: Axis) -> Option<Rectangle> {
        self.note(
            origin,
            "a Nether portal is made by the blocks the simulator holds: with the land of a real world around it, it may stand elsewhere",
        );
        let dir = if axis == Axis::X { Dir::East } else { Dir::South };
        let min_y = self.min_y();
        let top = self.max_y().min(min_y + self.dimension().kind().logical_height - 1);
        let (mut full, mut partial): (Option<(f64, Pos)>, Option<(f64, Pos)>) = (None, None);
        for column in spiral(origin, 16) {
            let height = top.min(self.heightmap_motion_blocking(column.x, column.z));
            if !self.border.contains_block(column) || !self.border.contains_block(column.offset_n(dir, 1)) {
                continue;
            }
            let mut y = height;
            while y >= min_y {
                let at = |y| Pos::new(column.x, y, column.z);
                if self.portal_replaces(at(y)) {
                    let first = y;
                    while y > min_y && self.portal_replaces(at(y - 1)) {
                        y -= 1;
                    }
                    let room = first - y;
                    if y + 4 <= top && (room <= 0 || room >= 3) && self.can_host_frame(at(y), dir, 0) {
                        let d = at(y) - origin;
                        let far = d.x as f64 * d.x as f64 + d.y as f64 * d.y as f64 + d.z as f64 * d.z as f64;
                        if self.can_host_frame(at(y), dir, -1)
                            && self.can_host_frame(at(y), dir, 1)
                            && full.is_none_or(|f| f.0 > far)
                        {
                            full = Some((far, at(y)));
                        }
                        if full.is_none() && partial.is_none_or(|p| p.0 > far) {
                            partial = Some((far, at(y)));
                        }
                    }
                }
                y -= 1;
            }
        }
        let obsidian = self.default_by_id("minecraft:obsidian")?;
        let at = match full.or(partial) {
            Some((_, at)) => at,
            None => {
                let (low, high) = ((min_y + 1).max(70), top - 9);
                if high < low {
                    return None;
                }
                let at = Pos::new(origin.x, origin.y.clamp(low, high), origin.z).offset_n(dir, -1);
                let at = self.border.clamp_to_block([at.x as f64, at.y as f64, at.z as f64]);
                for side in -1..2 {
                    for w in 0..2 {
                        for h in -1..3 {
                            let state = if h < 0 { obsidian } else { self.air() };
                            let p = at.offset_n(dir, w).offset_n(dir.clockwise(), side).offset_n(Dir::Up, h);
                            self.set_block(p, state, flag::ALL);
                        }
                    }
                }
                at
            }
        };
        for w in -1..3 {
            for h in -1..4 {
                if w == -1 || w == 2 || h == -1 || h == 3 {
                    self.set_block(at.offset_n(dir, w).offset_n(Dir::Up, h), obsidian, flag::ALL);
                }
            }
        }
        let portal = self.default_by_id("minecraft:nether_portal")?;
        let portal: StateId = self.p.data.with(portal, "axis", if axis == Axis::X { "x" } else { "z" });
        for w in 0..2 {
            for h in 0..3 {
                self.set_block(at.offset_n(dir, w).offset_n(Dir::Up, h), portal, flag::CLIENTS | flag::KNOWN_SHAPE);
            }
        }
        Some(Rectangle { min: at, width: 2, height: 3 })
    }

    /// `EndPortalBlock.getPortalDestination`: to the End's platform, which is made whole, or from the
    /// End to the world's spawn point, or to where a player comes back.
    fn end_portal_exit(&mut self, i: usize) -> Option<Exit> {
        let player = self.is_player(i);
        let kept = Transition {
            pos: [0.0; 3],
            y_rot: 0.0,
            x_rot: 0.0,
            keeps: [false; 3],
            keeps_y_rot: false,
            keeps_x_rot: true,
            keeps_delta: [true; 3],
            turns_delta: true,
        };
        if self.dimension() != Dimension::TheEnd {
            self.in_level(Dimension::TheEnd, |s| s.create_end_platform(END_SPAWN_POINT.below()))?;
            let [x, y, z] = bottom_center(END_SPAWN_POINT);
            let pos = [x, if player { y - 1.0 } else { y }, z];
            // `Direction.WEST.toYRot()`.
            return Some((Dimension::TheEnd, Transition { pos, y_rot: 90.0, ..kept }, None));
        }
        let at = self.entities[i].block_pos();
        // `findRespawnPositionAndUseSpawnBlock(false, ...)`, whose transition has no relatives.
        let own = self.player_state(i).and_then(|p| p.respawn);
        if let Some(own) = own
            && let Some((pos, y_rot, x_rot)) = self.in_level(own.dimension, |s| s.respawn_place(&own)).flatten()
        {
            let there = Transition { pos, y_rot, x_rot, keeps_x_rot: false, keeps_delta: [false; 3], turns_delta: false, ..kept };
            return Some((own.dimension, there, None));
        }
        let spawn = self.world_spawn();
        if spawn.is_none() {
            self.note(at, "the world's spawn point, where the End's portal leads, is not known: it is taken to be at 0 0");
        }
        if player {
            self.note(at, "a player from the End comes out over the world's spawn point, not at a random spot around");
        }
        let (to, x, z, yaw, pitch) =
            spawn.map_or((Dimension::Overworld, 0, 0, 0.0, 0.0), |s| (s.dimension, s.pos.x, s.pos.z, s.yaw, s.pitch));
        // `Entity.adjustSpawnLocation`.
        let top = self.in_level(to, |s| s.heightmap_pos(Pos::new(x, 0, z), true))?;
        let mut transition = Transition { pos: bottom_center(top), y_rot: yaw, x_rot: pitch, keeps_y_rot: true, ..kept };
        if player {
            // `TeleportTransition.createDefault` has no relatives.
            transition =
                Transition { keeps_y_rot: false, keeps_x_rot: false, keeps_delta: [false; 3], turns_delta: false, ..transition };
        }
        Some((to, transition, None))
    }

    /// `ServerPlayer.findRespawnAndUseSpawnBlock` in this level, without using up an anchor's
    /// charge: where the player stands, its yaw and its pitch, or `None` when its bed is gone.
    fn respawn_place(&self, at: &Respawn) -> Option<([f64; 3], f32, f32)> {
        let (pos, s) = (at.pos, self.get(at.pos));
        let beside = |stand: [f64; 3]| (stand, look_at_yaw(stand, pos), 0.0);
        let charged = || at.forced || self.p.data.get(s, "charges") != Some("0");
        if self.p.info(s).is_a("RespawnAnchorBlock") && charged() && self.dimension_type().respawn_anchor_works {
            return self.anchor_stand_up_position(pos).map(beside);
        }
        if self.is_bed(pos) && self.bed_rule_holds(self.bed_rule(s).can_set_spawn) {
            let facing = self.p.data.get(s, "facing").and_then(Dir::parse)?;
            return self.find_stand_up_position("minecraft:player", pos, facing, at.y_rot).map(beside);
        }
        // `Block.isPossibleToRespawnInThis`.
        let free = |p: Pos| {
            let info = self.p.info(self.get(p));
            let always = ["BasePressurePlateBlock", "SignBlock", "AbstractBannerBlock"];
            always.iter().any(|c| info.is_a(c)) || !self.solid(p) && !info.is_a("LiquidBlock") && !info.is_a("BubbleColumnBlock")
        };
        let [x, y, z] = [pos.x as f64 + 0.5, pos.y as f64 + 0.1, pos.z as f64 + 0.5];
        (at.forced && free(pos) && free(pos.above())).then_some(([x, y, z], at.y_rot, at.x_rot))
    }

    /// `EndPlatformFeature.createEndPlatform(level, origin, true)`.
    fn create_end_platform(&mut self, origin: Pos) {
        let Some(obsidian) = self.default_by_id("minecraft:obsidian") else { return };
        for dz in -2..=2 {
            for dx in -2..=2 {
                for dy in -1..3 {
                    let at = origin + Pos::new(dx, dy, dz);
                    let state = if dy == -1 { obsidian } else { self.air() };
                    // `is(Blocks.AIR)`: cave air is replaced too.
                    if self.block(self.get(at)) != self.block(state) {
                        self.destroy_block(at, true, UPDATE_LIMIT);
                        self.set_block(at, state, flag::ALL);
                    }
                }
            }
        }
    }

    // Changing levels.

    /// `Entity.teleport`, to a level of the server that may be this one. Returns the entity's id if
    /// it went; its index is then one of the level `to`.
    pub(crate) fn teleport_to(&mut self, i: usize, to: Dimension, t: &Transition, as_passenger: bool) -> Option<u64> {
        let uid = self.entities[i].uid;
        if to == self.dimension() {
            self.teleport(i, t, as_passenger);
            return Some(uid);
        }
        if !self.entities[i].alive || !self.others.iter().any(|s| s.dimension() == to) {
            return None;
        }
        if self.is_player(i) { self.carry_player(i, to, t, as_passenger) } else { self.remake_entity(i, to, t, as_passenger) }
    }

    /// `ServerPlayer.teleport` to another level: the same player goes on there.
    fn carry_player(&mut self, i: usize, to: Dimension, t: &Transition, as_passenger: bool) -> Option<u64> {
        if !as_passenger {
            self.remove_vehicle(i);
        }
        // The menu of a block or an entity left behind closes in the check that follows.
        if self.player_state(i).is_some_and(|p| p.container_menu.is_some()) {
            self.close_container(i);
        }
        let from = Stance { vel: self.known_movement(i), ..self.stance(i) };
        // `Entity.setRemoved`: what rides it gets off.
        for uid in self.entities[i].passengers.clone() {
            if let Some(p) = self.index_of(uid) {
                self.entity_stop_riding(p);
            }
        }
        let e: Entity = self.entities[i].clone();
        let uid = e.uid;
        self.leave_for(i, to);
        self.in_level(to, |s| {
            let j = s.add_moved_entity(e);
            s.set_stance(j, &from, t);
            s.mob_stop_using_item(j);
            if let Some(p) = s.living_mut(j).player.as_mut() {
                p.teleported = true;
            }
            uid
        })
    }

    /// `Entity.teleportCrossDimension`, with the overrides of `teleport` and `restoreFrom`.
    fn remake_entity(&mut self, i: usize, to: Dimension, t: &Transition, as_passenger: bool) -> Option<u64> {
        if self.is_mob(i) {
            // `AbstractVillager.teleport` ends a trade.
            self.mob_kind(i).clear_trading_player(self, i);
        }
        if !as_passenger {
            self.entity_stop_riding(i);
        }
        let riders = self.entities[i].passengers.clone();
        self.eject_passengers(i);
        let mut crossed = Vec::new();
        for rider in riders {
            if let Some(p) = self.index_of(rider) {
                let seat = self.passenger_transition(i, p, t);
                crossed.extend(self.teleport_to(p, to, &seat, true));
            }
        }
        let Nbt::Compound(tag) = self.saved_entity(i) else { return None };
        let id = self.entity_type_id(i);
        let from = self.stance(i);
        let e = &self.entities[i];
        let kept = Kept {
            uid: e.uid,
            portal_cooldown: e.portal_cooldown,
            portal: e.portal.clone(),
            owner: e.owner,
            by_player: matches!(e.kind, EntityKind::PrimedTnt { by_player: true, .. }),
        };
        // `removeAfterChangingDimensions`: no lead drops.
        self.remove_leash(i);
        self.leave_for(i, to);
        self.in_level(to, |s| s.arrive(&id, &tag, kept, &from, t, &crossed)).flatten()
    }

    /// The half of `teleportCrossDimension` that runs in the level gone to.
    fn arrive(&mut self, id: &str, tag: &Map, kept: Kept, from: &Stance, t: &Transition, riders: &[u64]) -> Option<u64> {
        let uid = kept.uid;
        let j = self.restore_entity(id, tag, uid)?;
        let e = &mut self.entities[j];
        e.portal_cooldown = kept.portal_cooldown;
        e.portal = kept.portal;
        e.owner = kept.owner;
        if let EntityKind::PrimedTnt { by_player, .. } = &mut e.kind {
            *by_player = kept.by_player;
        }
        self.set_stance(j, from, t);
        for &rider in riders {
            if let (Some(p), Some(v)) = (self.index_of(rider), self.index_of(uid)) {
                self.entity_start_riding_with(p, v, true, false);
            }
        }
        self.reset_empty_time();
        match self.entities[j].kind {
            EntityKind::PrimedTnt { .. } => self.entities[j].used_portal = true,
            EntityKind::Item { .. } => self.merge_with_neighbours(j),
            EntityKind::Thrown { what: Throwable::EnderPearl, .. } => self.place_portal_ticket(self.entities[j].block_pos()),
            _ => {}
        }
        Some(uid)
    }

    /// `RemovalReason.CHANGED_DIMENSION`, which neither drops anything nor loses the scores.
    fn leave_for(&mut self, i: usize, to: Dimension) {
        self.entities[i].alive = false;
        self.entities[i].moved_to = Some(to);
    }

    /// `PositionMoveRotation.of(entity)`, with the movement of an entity no player steers.
    fn stance(&self, i: usize) -> Stance {
        let e = &self.entities[i];
        Stance { pos: e.pos, vel: e.vel, y_rot: self.entity_y_rot(i), x_rot: self.entity_rot(i).1 }
    }
}

/// What an entity carries over that is not saved with it.
struct Kept {
    uid: u64,
    portal_cooldown: i32,
    portal: Option<Process>,
    owner: Option<u64>,
    by_player: bool,
}

/// `PositionMoveRotation.calculateAbsolute` of the movement.
pub(crate) fn turned_delta(from: &Stance, t: &Transition, y_rot: f32, x_rot: f32) -> [f64; 3] {
    let vel = if t.turns_delta { turn(from.vel, from.x_rot - x_rot, from.y_rot - y_rot) } else { from.vel };
    std::array::from_fn(|k| if t.keeps_delta[k] { vel[k] } else { 0.0 })
}

/// `Vec3.atBottomCenterOf`.
fn bottom_center(p: Pos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5]
}

/// `PortalShape.getRelativePosition`: how far right and up in the portal, 0 to 1, and how far
/// before its middle.
fn relative_position(area: &Rectangle, axis: Axis, pos: [f64; 3], w: f32, h: f32) -> [f64; 3] {
    let (wd, ht) = (w as f64, h as f64);
    let (width, height) = (area.width as f64 - wd, area.height as f64 - ht);
    let (across, before, other) = if axis == Axis::X { (pos[0], pos[2], Axis::Z) } else { (pos[2], pos[0], Axis::X) };
    let start = along(area.min, axis) as f64 + wd / 2.0;
    let right = if width > 0.0 { ((across - start) / width).clamp(0.0, 1.0) } else { 0.5 };
    let up = if height > 0.0 { ((pos[1] - area.min.y as f64) / height).clamp(0.0, 1.0) } else { 0.0 };
    [right, up, before - (along(area.min, other) as f64 + 0.5)]
}

/// `BlockPos.spiralAround(center, radius, EAST, SOUTH)`.
fn spiral(center: Pos, radius: i32) -> Vec<Pos> {
    const TURNS: [Dir; 4] = [Dir::East, Dir::South, Dir::West, Dir::North];
    let mut out = Vec::new();
    let mut at = center.offset(Dir::South);
    let (mut leg, mut size, mut index) = (-1, 0, 0);
    loop {
        at = at.offset(TURNS[((leg + 4) % 4) as usize]);
        if index >= size {
            if leg >= 4 * radius {
                return out;
            }
            leg += 1;
            index = 0;
            size = leg / 2 + 1;
        }
        index += 1;
        out.push(at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Worked out from `spiralAround`: it starts at the centre and winds east, south, west, north.
    #[test]
    fn the_spiral_winds_out_from_the_centre() {
        let all = spiral(Pos::new(0, 0, 0), 16);
        let first: Vec<_> = all[..10].iter().map(|p| (p.x, p.z)).collect();
        assert_eq!(first, [(0, 0), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1), (2, -1)]);
        let distinct: std::collections::HashSet<_> = all.iter().map(|p| (p.x, p.z)).collect();
        assert_eq!((all.len(), distinct.len()), (33 * 33, 33 * 33));
    }

    #[test]
    fn the_largest_rectangle_in_columns() {
        assert_eq!(max_rectangle(&[3, 3]), (0, 1, 3));
        assert_eq!(max_rectangle(&[1, 4, 4, 1]), (1, 2, 4));
        assert_eq!(max_rectangle(&[2, 2, 5]), (0, 2, 2));
    }
}

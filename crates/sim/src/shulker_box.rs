//! A shulker box's lid, as `ShulkerBoxBlockEntity`: opening takes ten ticks and pushes what is in
//! the way, and while it is open at all the box is no full block, so it conducts no redstone,
//! smothers nothing and holds things up only by its back.

use crate::Sim;
use crate::blocks::P;
use crate::entity::{Aabb, EntityKind};
use crate::level::{UPDATE_LIMIT, flag};
use crate::mob::kinds::{progress_aabb, progress_delta_aabb};
use crate::vibration::{Context, GameEvent, Source};
use rdk_core::data::{StateId, Support};
use rdk_core::{Dir, Pos};

/// `ShulkerBoxBlockEntity.AnimationStatus`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Status {
    #[default]
    Closed,
    Opening,
    Opened,
    Closing,
}

/// `openCount`, `animationStatus`, `progress` and `progressOld`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Lid {
    open_count: i32,
    status: Status,
    progress: f32,
    progress_old: f32,
}

impl Lid {
    /// `getProgress(1.0F)`.
    fn shown(&self) -> f32 {
        self.progress_old + 1.0 * (self.progress - self.progress_old)
    }
}

fn step(d: Dir) -> [f64; 3] {
    let v = d.vec();
    [v.x as f64, v.y as f64, v.z as f64]
}

impl Sim {
    fn shulker_lid(&self, pos: Pos) -> Option<&Lid> {
        // Most worlds have no box open: skip the block entity lookup.
        if self.shulker_lids.is_empty() {
            return None;
        }
        self.shulker_lids.get(&self.bes.get(pos)?.uid)
    }

    /// The shulker box at `pos` that is not a full block now, by its lid.
    pub(crate) fn shulker_lid_open(&self, pos: Pos) -> Option<f32> {
        self.shulker_lid(pos).map(Lid::shown).filter(|&p| p != 0.0)
    }

    /// `ShulkerBoxBlock.getShape`, relative to the block, or `None` for a closed box or any
    /// other block.
    pub(crate) fn open_shulker_shape(&self, pos: Pos) -> Option<Aabb> {
        let progress = self.shulker_lid_open(pos)?;
        let facing = self.p.dir(self.get(pos), P::Facing);
        Some(progress_aabb(1.0, facing, 0.5 * progress, [0.5, 0.0, 0.5]))
    }

    /// `ShulkerBoxBlockEntity.isClosed`, true of every other block.
    pub(crate) fn shulker_box_closed(&self, pos: Pos) -> bool {
        self.shulker_lid(pos).is_none_or(|l| l.status == Status::Closed)
    }

    /// `ShulkerBoxBlock.getBlockSupportShape` of a box that is not closed: a sixteenth at its
    /// back; `None` for a closed box or any other block.
    pub(crate) fn open_shulker_supports(&self, pos: Pos, face: Dir, support: Support) -> Option<bool> {
        if self.shulker_box_closed(pos) {
            return None;
        }
        let back = self.p.dir(self.get(pos), P::Facing).opposite();
        let mut b = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let thin = 1.0 / 16.0;
        match back {
            Dir::Down => b[4] = thin,
            Dir::Up => b[1] = 1.0 - thin,
            Dir::North => b[5] = thin,
            Dir::South => b[2] = 1.0 - thin,
            Dir::West => b[3] = thin,
            Dir::East => b[0] = 1.0 - thin,
        }
        Some(crate::push::boxes_support(&[b], face, support))
    }

    /// `BlockState.isRedstoneConductor(level, pos)`: an open shulker box is no full block.
    pub(crate) fn conductor_at(&self, pos: Pos) -> bool {
        self.conductor(self.get(pos)) && self.shulker_lid_open(pos).is_none()
    }

    /// `BlockState.isCollisionShapeFullBlock(level, pos)`. A moving piston has a dynamic shape, so
    /// the block it carries counts as full once it has come all the way, a tick before it lands.
    pub(crate) fn full_collision_at(&self, pos: Pos) -> bool {
        if let Some(m) = self.bes.moving(pos) {
            return crate::push::fills_block(&self.moving_boxes(m));
        }
        self.p.has_flag(self.get(pos), rdk_core::data::flags::FULL_COLLISION) && self.shulker_lid_open(pos).is_none()
    }

    /// `ShulkerBoxBlock.canOpen`: a closed box needs the half block its lid moves into free.
    pub(crate) fn shulker_box_can_open(&self, pos: Pos) -> bool {
        if !self.shulker_box_closed(pos) {
            return true;
        }
        let facing = self.p.dir(self.get(pos), P::Facing);
        let at = [pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5];
        let b = progress_delta_aabb(1.0, facing, 0.0, 0.5, at);
        let d = 1.0e-6;
        let b = [b[0] + d, b[1] + d, b[2] + d, b[3] - d, b[4] - d, b[5] - d];
        self.no_collision(&b, &crate::entity::CollCtx::EMPTY)
    }

    fn shulker_lid_mut(&mut self, pos: Pos) -> Option<&mut Lid> {
        let uid = self.bes.get(pos)?.uid;
        Some(self.shulker_lids.entry(uid).or_default())
    }

    /// `ShulkerBoxBlockEntity.startOpen` by entity `who`.
    pub(crate) fn shulker_box_start_open(&mut self, pos: Pos, who: usize) {
        if self.is_spectator(who) {
            return;
        }
        let Some(lid) = self.shulker_lid_mut(pos) else { return };
        lid.open_count = lid.open_count.max(0) + 1;
        let count = lid.open_count;
        self.block_event(pos, self.block(self.get(pos)), 1, count);
        if count == 1 {
            let by = Source::Entity(self.entities[who].uid);
            self.game_event_at(GameEvent::ContainerOpen, pos, Context::of(Some(by), None));
            // RANDOM: `level.getRandom().nextFloat() * 0.1F + 0.9F`, the opening sound's pitch.
            self.random.next_float();
        }
    }

    /// `ShulkerBoxBlockEntity.stopOpen` by entity `who`.
    pub(crate) fn shulker_box_stop_open(&mut self, pos: Pos, who: usize) {
        if self.is_spectator(who) {
            return;
        }
        let Some(lid) = self.shulker_lid_mut(pos) else { return };
        lid.open_count -= 1;
        let count = lid.open_count;
        self.block_event(pos, self.block(self.get(pos)), 1, count);
        if count <= 0 {
            let by = Source::Entity(self.entities[who].uid);
            self.game_event_at(GameEvent::ContainerClose, pos, Context::of(Some(by), None));
            // RANDOM: `level.getRandom().nextFloat() * 0.1F + 0.9F`, the closing sound's pitch.
            self.random.next_float();
        }
    }

    /// `ShulkerBoxBlockEntity.triggerEvent`: event 1 sets the open count, and 0 or 1 starts the
    /// lid moving.
    pub(crate) fn shulker_box_event(&mut self, pos: Pos, a: i32, b: i32) -> bool {
        if a != 1 {
            return false;
        }
        if let Some(lid) = self.shulker_lid_mut(pos) {
            lid.open_count = b;
            match b {
                0 => lid.status = Status::Closing,
                1 => lid.status = Status::Opening,
                _ => {}
            }
        }
        true
    }

    /// `ShulkerBoxBlockEntity.updateAnimation`.
    pub(crate) fn shulker_box_tick(&mut self, pos: Pos, s: StateId) {
        let Some(lid) = self.shulker_lid(pos).copied() else { return };
        let uid = self.bes.get(pos).map_or(0, |b| b.uid);
        self.shulker_lids.get_mut(&uid).expect("a lid").progress_old = lid.progress;
        let old = lid.progress;
        match lid.status {
            Status::Closed => {
                if lid.open_count == 0 {
                    self.shulker_lids.remove(&uid);
                } else {
                    self.set_shulker_progress(uid, 0.0, None);
                }
            }
            Status::Opening => {
                let progress = old + 0.1;
                self.set_shulker_progress(uid, progress, None);
                if old == 0.0 {
                    self.shulker_box_updates(pos, s);
                }
                if progress >= 1.0 {
                    self.set_shulker_progress(uid, 1.0, Some(Status::Opened));
                    self.shulker_box_updates(pos, s);
                }
                self.shulker_box_push(pos, uid);
            }
            Status::Opened => self.set_shulker_progress(uid, 1.0, None),
            Status::Closing => {
                let progress = old - 0.1;
                self.set_shulker_progress(uid, progress, None);
                if old == 1.0 {
                    self.shulker_box_updates(pos, s);
                }
                if progress <= 0.0 {
                    self.set_shulker_progress(uid, 0.0, Some(Status::Closed));
                    self.shulker_box_updates(pos, s);
                }
            }
        }
    }

    fn set_shulker_progress(&mut self, uid: u64, progress: f32, status: Option<Status>) {
        if let Some(lid) = self.shulker_lids.get_mut(&uid) {
            lid.progress = progress;
            lid.status = status.unwrap_or(lid.status);
        }
    }

    /// `doNeighborUpdates`.
    fn shulker_box_updates(&mut self, pos: Pos, s: StateId) {
        self.update_neighbour_shapes(s, pos, flag::ALL, UPDATE_LIMIT);
        self.update_neighbors_at(pos, self.block(s));
    }

    /// `moveCollidedEntities`: what the lid's next stretch meets is moved its whole depth and a
    /// hundredth more. The stretch is a full block along, twice as fast as the lid shown.
    fn shulker_box_push(&mut self, pos: Pos, uid: u64) {
        let s = self.get(pos);
        if !self.p.info(s).is_a("ShulkerBoxBlock") {
            return;
        }
        let Some(lid) = self.shulker_lids.get(&uid).copied() else { return };
        let facing = self.p.dir(s, P::Facing);
        let at = [pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5];
        let area = progress_delta_aabb(1.0, facing, lid.progress_old, lid.progress, at);
        let v = step(facing);
        let delta = std::array::from_fn(|k| (area[k + 3] - area[k] + 0.01) * v[k]);
        for i in self.entities_in(&area, |_| true) {
            // `Level.getEntities(null, box)` passes spectators by.
            if self.is_spectator(i) || crate::entity::ignores_pistons(&self.entities[i]) {
                continue;
            }
            self.shulker_box_move(i, delta);
        }
    }

    /// `Entity.move(MoverType.SHULKER_BOX, delta)`, with each type's own `move`.
    pub(crate) fn shulker_box_move(&mut self, i: usize, delta: [f64; 3]) {
        match &self.entities[i].kind {
            EntityKind::Attached(_) => self.attached_moved(i, delta),
            EntityKind::Living(l) if l.id == "minecraft:shulker" => {
                self.shulker_teleport_somewhere(i);
            }
            EntityKind::Minecart(_) => self.minecart_move(i, delta, false),
            _ => {
                self.entity_move(i, delta);
                self.projectile_pushed(i);
            }
        }
    }
}

//! Boats and rafts, with and without a chest: `AbstractBoat` floating, drifting, sliding on land
//! and riding bubble columns as the server moves it, standing still while a player steers it, `VehicleEntity` taking damage and breaking,
//! `AbstractChestBoat` holding 27 slots that hoppers reach, and `BoatDispenseItemBehavior`.
//!
//! [`Sim::paddle_boat`] and [`Sim::move_vehicle`] move a boat for the player that steers it.

use crate::Sim;
use crate::entity::{Aabb, EntityKind, cell};
use crate::fluids::FluidKind;
use crate::vibration::{Context, GameEvent, Source};
use crate::world::{Inventory, Stack};
use rdk_core::{Dir, Pos};

/// `EntityTypes` sizes every boat and raft alike.
pub(crate) const WIDTH: f32 = 1.375;
pub(crate) const HEIGHT: f32 = 0.5625;

/// `AbstractBoat.Status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    InWater,
    UnderWater,
    UnderFlowingWater,
    OnLand,
    InAir,
}

/// A boat's own state beside what every entity has.
#[derive(Clone, Debug)]
pub struct Boat {
    /// The entity type, which is also the item it drops.
    pub id: String,
    /// A chest boat's slots.
    pub items: Option<Inventory>,
    /// `getLeashHolder`, by entity id.
    pub leash_holder: Option<u64>,
    /// A chest boat's `lootTable` and `lootTableSeed`, until something reads its slots.
    pub loot: Option<(String, i64)>,
    pub y_rot: f32,
    pub status: Option<Status>,
    old_status: Option<Status>,
    pub(crate) out_of_control: f32,
    delta_rotation: f32,
    water_level: f64,
    land_friction: f32,
    last_yd: f64,
    /// `getPaddleState` of the left and right paddle, and `paddlePositions`.
    pub(crate) paddles: [bool; 2],
    paddle_positions: [f32; 2],
    /// The boat as the client that steers it has it.
    pub(crate) helm: Option<Box<crate::steer::Helm>>,
    above_bubble: bool,
    bubble_down: bool,
    bubble_time: i32,
    /// `VehicleEntity`'s damage, hurt time and hurt direction.
    pub damage: f32,
    hurt_time: i32,
    hurt_dir: i32,
}

/// Whether an entity type is a raft (`Raft`, `ChestRaft`), whose riders sit higher.
pub(crate) fn is_raft(id: &str) -> bool {
    id.ends_with("_raft")
}

/// `AbstractBoat.getMaxPassengers`: one beside a chest, two otherwise.
pub(crate) fn max_passengers(id: &str) -> usize {
    if id.contains("_chest_") { 1 } else { 2 }
}

/// `getSinglePassengerXOffset`: a chest boat seats its rider forward of the chest.
pub(crate) fn single_passenger_offset(id: &str) -> f32 {
    if id.contains("_chest_") { 0.15 } else { 0.0 }
}

/// `deltaRotation`, which turns riders with the boat.
pub(crate) fn delta_rotation(sim: &Sim, i: usize) -> f32 {
    sim.boat(i).delta_rotation
}

/// Whether an entity type is a boat or raft.
pub fn is_boat(id: &str) -> bool {
    let id = id.trim_start_matches("minecraft:");
    id.ends_with("_boat") || id.ends_with("_raft")
}

impl Boat {
    fn new(id: &str) -> Boat {
        let id = format!("minecraft:{}", id.trim_start_matches("minecraft:"));
        let chest = id.contains("_chest_");
        Boat {
            id,
            items: chest.then(|| Inventory::new(27)),
            leash_holder: None,
            loot: None,
            y_rot: 0.0,
            status: None,
            old_status: None,
            out_of_control: 0.0,
            delta_rotation: 0.0,
            water_level: 0.0,
            land_friction: 0.0,
            last_yd: 0.0,
            paddles: [false; 2],
            paddle_positions: [0.0; 2],
            helm: None,
            above_bubble: false,
            bubble_down: false,
            bubble_time: 0,
            damage: 0.0,
            hurt_time: 0,
            hurt_dir: 1,
        }
    }

    pub(crate) fn delta_rotation(&self) -> f32 {
        self.delta_rotation
    }

    /// The part of `AbstractBoat.controlBoat` that turns the boat, by `turn` degrees a tick more.
    pub(crate) fn turn_by(&mut self, turn: f32) {
        self.delta_rotation += turn;
        self.y_rot += self.delta_rotation;
    }

    /// Puts what a client keeps of a boat in place of what the server does.
    pub(crate) fn set_client(&mut self, delta_rotation: f32, status: Option<Status>, last_yd: f64) {
        (self.delta_rotation, self.status, self.last_yd) = (delta_rotation, status, last_yd);
    }

    /// `AbstractBoat.isUnderWater`.
    fn under_water(&self) -> bool {
        matches!(self.status, Some(Status::UnderWater | Status::UnderFlowingWater))
    }
}

impl Sim {
    pub(crate) fn boat(&self, i: usize) -> &Boat {
        match &self.entities[i].kind {
            EntityKind::Boat(b) => b,
            _ => unreachable!("not a boat"),
        }
    }

    pub(crate) fn boat_mut_at(&mut self, i: usize) -> &mut Boat {
        match &mut self.entities[i].kind {
            EntityKind::Boat(b) => b,
            _ => unreachable!("not a boat"),
        }
    }

    /// Puts a boat of entity type `id` at `at` turned to `y_rot`, as `/summon` would. `None` when
    /// `id` is no boat.
    pub fn summon_boat(&mut self, id: &str, at: [f64; 3], y_rot: f32) -> Option<u64> {
        let full = format!("minecraft:{}", id.trim_start_matches("minecraft:"));
        if !is_boat(&full) || !self.p.data.entities.iter().any(|(e, _)| *e == full) {
            return None;
        }
        let mut b = Boat::new(&full);
        b.y_rot = y_rot;
        let i = self.add_entity(EntityKind::Boat(Box::new(b)), at, [0.0; 3]);
        Some(self.entities[i].uid)
    }

    /// A boat's state, by its id.
    pub fn boat_by_id(&self, uid: u64) -> Option<&Boat> {
        self.entities.iter().find(|e| e.uid == uid && e.alive).and_then(|e| match &e.kind {
            EntityKind::Boat(b) => Some(&**b),
            _ => None,
        })
    }

    /// A boat's state to change, by its id.
    pub fn boat_by_id_mut(&mut self, uid: u64) -> Option<&mut Boat> {
        self.entities.iter_mut().find(|e| e.uid == uid && e.alive).and_then(|e| match &mut e.kind {
            EntityKind::Boat(b) => Some(&mut **b),
            _ => None,
        })
    }

    /// The start of `AbstractBoat.tick`: what the boat floats in or stands on now.
    pub(crate) fn boat_update_status(&mut self, i: usize) {
        let status = self.boat_status(i);
        let b = self.boat_mut_at(i);
        b.old_status = b.status;
        b.status = Some(status);
    }

    /// `AbstractBoat.tick` on the server.
    pub(crate) fn boat_tick(&mut self, i: usize) {
        self.boat_update_status(i);
        let b = self.boat_mut_at(i);
        if b.under_water() {
            b.out_of_control += 1.0;
        } else {
            b.out_of_control = 0.0;
        }
        if b.hurt_time > 0 {
            b.hurt_time -= 1;
        }
        if b.damage > 0.0 {
            b.damage -= 1.0;
        }
        // `ejectPassengers` after 60 ticks under water, before the hurt time counts down; the
        // order does not matter on the server.
        if self.boat(i).out_of_control >= 60.0 {
            self.eject_passengers(i);
        }
        // `Entity.tick`, which is `baseTick`.
        self.handle_portal(i);
        if self.entities[i].is_gone() {
            return;
        }
        self.fluid_interaction(i);
        self.burn_tick(i);
        if self.entities[i].is_gone() {
            return;
        }
        if !self.entities[i].first_tick && self.entities[i].in_lava > 0.0 {
            self.entities[i].fall_distance *= 0.5;
        }
        // `checkBelowWorld`.
        if self.entities[i].pos[1] < (self.min_y() - 64) as f64 {
            self.entities[i].alive = false;
            return;
        }
        self.entities[i].first_tick = false;
        self.tick_leash(i);
        // `isLocalInstanceAuthoritative`: the client of a player that steers the boat moves it.
        if self.controlling_player(i).is_some() {
            self.entities[i].vel = [0.0; 3];
            self.boat_mut_at(i).delta_rotation = 0.0;
        } else {
            let b = self.boat_mut_at(i);
            b.paddles = [false; 2];
            b.helm = None;
            self.float_boat(i);
            self.entity_move(i, self.entities[i].vel);
        }
        for _ in 0..2 {
            if self.entities[i].is_gone() {
                return;
            }
            self.apply_block_effects(i);
        }
        if self.entities[i].is_gone() {
            return;
        }
        self.tick_bubble_column(i);
        self.tick_paddles(i);
        self.boat_push_entities(i);
    }

    /// The strokes of the paddles, each of which draws the pitch of its sound; there is none in
    /// the air (`getPaddleSound`).
    fn tick_paddles(&mut self, i: usize) {
        use std::f32::consts::PI;
        let steered = self.controlling_player(i).is_some();
        for side in 0..2 {
            let b = self.boat_mut_at(i);
            if !steered || !b.paddles[side] {
                b.paddle_positions[side] = 0.0;
                continue;
            }
            let at = b.paddle_positions[side];
            b.paddle_positions[side] = at + PI / 8.0;
            let stroke = at % (PI * 2.0) <= PI / 4.0 && (at + PI / 8.0) % (PI * 2.0) >= PI / 4.0;
            if stroke && self.boat_status(i) != Status::InAir {
                self.entities[i].random.next_float();
            }
        }
    }

    /// `AbstractBoat.getStatus`.
    fn boat_status(&mut self, i: usize) -> Status {
        let bb = self.entities[i].aabb();
        if let Some(s) = self.boat_under_water(&bb) {
            self.boat_mut_at(i).water_level = bb[4];
            return s;
        }
        let (in_water, level) = self.boat_check_in_water(&bb);
        self.boat_mut_at(i).water_level = level;
        if in_water {
            return Status::InWater;
        }
        let friction = self.ground_friction(&bb);
        if friction > 0.0 {
            self.boat_mut_at(i).land_friction = friction;
            Status::OnLand
        } else {
            Status::InAir
        }
    }

    fn water_here(&self, p: Pos) -> Option<crate::fluids::Fluid> {
        self.fluid_at(p).filter(|f| f.kind == FluidKind::Water)
    }

    /// `AbstractBoat.isUnderwater`: water over the top of the box.
    fn boat_under_water(&self, bb: &Aabb) -> Option<Status> {
        let max_y = bb[4] + 0.001;
        let mut under = false;
        for x in cell(bb[0])..bb[3].ceil() as i32 {
            for y in cell(bb[4])..max_y.ceil() as i32 {
                for z in cell(bb[2])..bb[5].ceil() as i32 {
                    let p = Pos::new(x, y, z);
                    if let Some(f) = self.water_here(p)
                        && max_y < (y as f32 + self.fluid_height(p)) as f64
                    {
                        if !f.source {
                            return Some(Status::UnderFlowingWater);
                        }
                        under = true;
                    }
                }
            }
        }
        under.then_some(Status::UnderWater)
    }

    /// `AbstractBoat.checkInWater`: whether water reaches over the bottom, and the highest water
    /// surface there, worked out in floats.
    fn boat_check_in_water(&self, bb: &Aabb) -> (bool, f64) {
        let mut level = -f64::MAX;
        let mut in_water = false;
        for x in cell(bb[0])..bb[3].ceil() as i32 {
            for y in cell(bb[1])..(bb[1] + 0.001).ceil() as i32 {
                for z in cell(bb[2])..bb[5].ceil() as i32 {
                    let p = Pos::new(x, y, z);
                    if self.water_here(p).is_some() {
                        let height = y as f32 + self.fluid_height(p);
                        level = level.max(height as f64);
                        in_water |= bb[1] < height as f64;
                    }
                }
            }
        }
        (in_water, level)
    }

    /// `AbstractBoat.getWaterLevelAbove`.
    fn water_level_above(&self, bb: &Aabb, last_yd: f64) -> f32 {
        let (x0, x1) = (cell(bb[0]), bb[3].ceil() as i32);
        let (z0, z1) = (cell(bb[2]), bb[5].ceil() as i32);
        let max_y = (bb[4] - last_yd).ceil() as i32;
        'rows: for y in cell(bb[4])..max_y {
            let mut height = 0.0f32;
            for x in x0..x1 {
                for z in z0..z1 {
                    let p = Pos::new(x, y, z);
                    if self.water_here(p).is_some() {
                        height = height.max(self.fluid_height(p));
                    }
                    if height >= 1.0 {
                        continue 'rows;
                    }
                }
            }
            if height < 1.0 {
                return y as f32 + height;
            }
        }
        (max_y + 1) as f32
    }

    /// `AbstractBoat.getGroundFriction`: the mean friction of the blocks a thin slab under the
    /// boat meets, corners left out; `NaN` over nothing, as the game divides by zero.
    fn ground_friction(&self, bb: &Aabb) -> f32 {
        let slab = [bb[0], bb[1] - 0.001, bb[2], bb[3], bb[1], bb[5]];
        let (x0, x1) = (cell(slab[0]) - 1, slab[3].ceil() as i32 + 1);
        let (y0, y1) = (cell(slab[1]) - 1, slab[4].ceil() as i32 + 1);
        let (z0, z1) = (cell(slab[2]) - 1, slab[5].ceil() as i32 + 1);
        let ctx = crate::projectile::empty_ctx();
        let mut friction = 0.0f32;
        let mut count = 0;
        for x in x0..x1 {
            for z in z0..z1 {
                let edges = (x == x0 || x == x1 - 1) as i32 + (z == z0 || z == z1 - 1) as i32;
                if edges == 2 {
                    continue;
                }
                for y in y0..y1 {
                    if edges > 0 && (y == y0 || y == y1 - 1) {
                        continue;
                    }
                    let p = Pos::new(x, y, z);
                    let s = self.get(p);
                    let info = self.p.info(s);
                    if info.is_a("LilyPadBlock") {
                        continue;
                    }
                    let (fx, fy, fz) = (x as f64, y as f64, z as f64);
                    // `Shapes.joinIsNotEmpty`, which an overlap under 1e-7 is not enough for.
                    let meets = self.collision_boxes(s, p, &ctx).iter().any(|b| {
                        let w = [b[0] + fx, b[1] + fy, b[2] + fz, b[3] + fx, b[4] + fy, b[5] + fz];
                        (0..3).all(|k| w[k + 3].min(slab[k + 3]) - w[k].max(slab[k]) >= 1.0e-7)
                    });
                    if meets {
                        friction += info.motion[0];
                        count += 1;
                    }
                }
            }
        }
        friction / count as f32
    }

    /// `AbstractBoat.floatBoat`.
    pub(crate) fn float_boat(&mut self, i: usize) {
        let mut vspeed = -self.entities[i].gravity();
        let mut buoyancy = 0.0f64;
        let mut inv_friction = 0.05f32;
        let (old, status) = (self.boat(i).old_status, self.boat(i).status);
        let h = HEIGHT as f64;
        if old == Some(Status::InAir) && status != Some(Status::InAir) && status != Some(Status::OnLand) {
            let y = self.entities[i].pos[1];
            self.boat_mut_at(i).water_level = y + h;
            let bb = self.entities[i].aabb();
            let last_yd = self.boat(i).last_yd;
            let target = (self.water_level_above(&bb, last_yd) - HEIGHT) as f64 + 0.101;
            let moved = [bb[0], bb[1] + (target - y), bb[2], bb[3], bb[4] + (target - y), bb[5]];
            if self.no_collision(&moved, &self.coll_ctx(i)) {
                let [x, _, z] = self.entities[i].pos;
                self.set_entity_pos(i, [x, target, z]);
                self.entities[i].vel[1] = 0.0;
                self.boat_mut_at(i).last_yd = 0.0;
            }
            self.boat_mut_at(i).status = Some(Status::InWater);
            return;
        }
        let b = self.boat(i);
        match status {
            Some(Status::InWater) => {
                buoyancy = (b.water_level - self.entities[i].pos[1]) / h;
                inv_friction = 0.9;
            }
            Some(Status::UnderFlowingWater) => {
                vspeed = -7.0e-4;
                inv_friction = 0.9;
            }
            Some(Status::UnderWater) => {
                buoyancy = 0.01f32 as f64;
                inv_friction = 0.45;
            }
            Some(Status::InAir) => inv_friction = 0.9,
            Some(Status::OnLand) => inv_friction = b.land_friction,
            None => {}
        }
        let f = inv_friction as f64;
        let v = &mut self.entities[i].vel;
        *v = [v[0] * f, v[1] + vspeed, v[2] * f];
        self.boat_mut_at(i).delta_rotation *= inv_friction;
        if buoyancy > 0.0 {
            let v = &mut self.entities[i].vel;
            v[1] = (v[1] + buoyancy * (0.04 / 0.65)) * 0.75;
        }
    }

    /// `AbstractBoat.checkFallDamage`: a boat keeps its last vertical speed and never takes fall
    /// damage nor tells the block it landed on.
    pub(crate) fn boat_fall(&mut self, i: usize, dy: f64) {
        self.boat_mut_at(i).last_yd = self.entities[i].vel[1];
        if self.entities[i].vehicle.is_some() {
            return;
        }
        if self.entities[i].on_ground {
            self.entities[i].fall_distance = 0.0;
        } else if self.water_here(self.entities[i].block_pos().below()).is_none() && dy < 0.0 {
            self.entities[i].fall_distance -= dy as f32 as f64;
        }
    }

    /// `AbstractBoat.onAboveBubbleColumn`, which replaces the push every other entity feels.
    pub(crate) fn boat_above_bubble(&mut self, i: usize, down: bool) {
        let b = self.boat_mut_at(i);
        b.above_bubble = true;
        b.bubble_down = down;
        if b.bubble_time == 0 {
            b.bubble_time = 60;
        }
        if !b.under_water() {
            let at = self.entities[i].block_pos();
            let r = &mut self.entities[i].random;
            if r.next_int(100) == 0 {
                // The splash sound's pitch and the particle's place are drawn on the server too.
                r.next_float();
                r.next_float();
                r.next_float();
                let pos = self.entities[i].pos;
                let by = self.controlling_player(i).map(|p| Source::Entity(self.entities[p].uid));
                self.game_event(GameEvent::Splash, pos, Context::of(by, None));
            }
            self.chance(at, "a boat over a bubble column splashes, with a game event, one tick in a hundred");
        }
    }

    /// The server half of `AbstractBoat.tickBubbleColumn`.
    fn tick_bubble_column(&mut self, i: usize) {
        let b = self.boat_mut_at(i);
        if !b.above_bubble {
            b.bubble_time = 0;
        }
        if b.bubble_time <= 0 {
            return;
        }
        b.bubble_time -= 1;
        let left = b.bubble_time;
        let diff = 60 - left - 1;
        let down = b.bubble_down;
        if diff > 0 && left == 0 {
            b.bubble_time = 0;
            if down {
                self.eject_passengers(i);
            }
            // `handleBubbleColumnEffect`, on the client of the player that steers it, if any. A
            // column that drags down has just thrown that player out.
            let steered = self.controlling_player(i).is_some();
            let v = &mut self.entities[i].vel;
            if down {
                v[1] += -0.7;
            } else if !steered {
                v[1] = 0.6;
            } else if let Some(h) = &mut self.boat_mut_at(i).helm {
                h.lift(0.6);
            }
        }
        self.boat_mut_at(i).above_bubble = false;
    }

    /// The end of `AbstractBoat.tick` (`pushEntities` there): a living entity narrower than the
    /// boat climbs aboard if there is room, and the rest close by are pushed.
    fn boat_push_entities(&mut self, i: usize) {
        let b = self.entities[i].aabb();
        let (r, ry) = (0.2f32 as f64, -0.01f32 as f64);
        let area = [b[0] - r, b[1] - ry, b[2] - r, b[3] + r, b[4] + ry, b[5] + r];
        // `EntitySelector.pushableBy(this)`: pushable, not riding with it.
        let found: Vec<usize> = self.entities_in(&area, |e| self.pushable(e)).into_iter().filter(|&j| j != i && self.teams_push(i, j)).collect();
        if found.is_empty() {
            return;
        }
        // A boat a player steers takes nobody aboard.
        let steered = self.controlling_player(i).is_some();
        let id = self.boat(i).id.clone();
        let uid = self.entities[i].uid;
        for j in found {
            if self.entities[i].is_gone() {
                return;
            }
            // `entity.hasPassenger(this)`: what this boat rides is not pushed.
            if self.entities[j].passengers.contains(&uid) {
                continue;
            }
            let aboard = !steered
                && self.entities[i].passengers.len() < max_passengers(&id)
                && self.entities[j].vehicle.is_none()
                && self.entities[j].size().0 < self.entities[i].size().0
                && self.is_living(j)
                && !self.entity_type_is(j, "minecraft:cannot_be_pushed_onto_boats");
            if aboard {
                self.entity_start_riding(j, i, false);
            } else {
                self.entity_pushed_by(i, j);
            }
        }
    }

    /// `VehicleEntity.hurtServer` for a boat: damage adds up ten to one, and past 40 it breaks.
    pub(crate) fn boat_hurt(&mut self, i: usize, source: &'static str, by: Option<u64>, amount: f32) -> bool {
        if !self.entities[i].alive {
            return true;
        }
        if self.kept_from_harm(i, source, by.map(Source::Entity)) {
            return false;
        }
        let b = self.boat_mut_at(i);
        b.hurt_dir = -b.hurt_dir;
        b.hurt_time = 10;
        b.damage += amount * 10.0;
        let damage = b.damage;
        let pos = self.entities[i].pos;
        self.game_event(GameEvent::EntityDamage, pos, Context::of(by.map(Source::Entity), None));
        // A creative player's hit discards it whatever the damage: a chest boat still spills.
        let creative = by.and_then(|u| self.index_of(u)).is_some_and(|p| self.is_player(p) && self.is_creative(p));
        if creative {
            self.unpack_vehicle_loot(i, None);
            self.remove_entity(i);
            let at = self.entities[i].pos;
            if let Some(inv) = self.boat_mut_at(i).items.take() {
                self.drop_contents(at, &inv);
                self.boat_mut_at(i).items = Some(Inventory::new(27));
            }
            // `AbstractBoat.remove`.
            self.drop_leash(i);
        } else if damage > 40.0 {
            self.boat_destroy(i);
        }
        true
    }

    /// `AbstractChestBoat.remove`, which spills the chest, and `AbstractBoat.remove`.
    pub(crate) fn boat_remove(&mut self, i: usize) {
        self.unpack_vehicle_loot(i, None);
        self.remove_entity(i);
        let at = self.entities[i].pos;
        if let Some(inv) = self.boat_mut_at(i).items.take() {
            self.drop_contents(at, &inv);
            self.boat_mut_at(i).items = Some(Inventory::new(27));
        }
        self.drop_leash(i);
    }

    /// `VehicleEntity.destroy`, with `AbstractChestBoat.remove` spilling the chest first.
    fn boat_destroy(&mut self, i: usize) {
        // `kill`: removed, which spills a chest boat's slots, then `ENTITY_DIE`.
        self.boat_remove(i);
        let at = self.entities[i].pos;
        let uid = self.entities[i].uid;
        self.game_event(GameEvent::EntityDie, at, Context::of(Some(Source::Entity(uid)), None));
        if self.rule_on("entity_drops", true) {
            let id = self.boat(i).id.clone();
            let max = self.p.data.item(&id).map_or(1, |it| it.max_stack);
            // `spawnAtLocation`, with the default pickup delay.
            let st = Stack { item: id, count: 1, max, components: None };
            self.spawn_item(at, self.with_entity_name(i, st), 10);
        }
        // `chestVehicleDestroyed` finds the slots already empty, yet still draws for each.
        if self.boat(i).items.is_some() && self.rule_on("entity_drops", true) {
            let inv = Inventory::new(27);
            self.drop_contents(at, &inv);
        }
    }

    /// `Containers.dropContents`: every slot draws a spot, empty or not.
    pub(crate) fn drop_contents(&mut self, at: [f64; 3], inv: &Inventory) {
        self.drop_stacks(at, &inv.items);
    }

    /// `Containers.dropContents` of a list of slots.
    pub(crate) fn drop_stacks(&mut self, at: [f64; 3], items: &[Option<crate::world::Stack>]) {
        for slot in items {
            match slot {
                Some(st) if st.count > 0 => self.drop_item_stack(at, st.clone()),
                _ => {
                    self.random.next_double();
                    self.random.next_double();
                    self.random.next_double();
                }
            }
        }
    }

    /// `BoatDispenseItemBehavior.execute`: a boat goes in the water in front, or on the air
    /// over water; anything else and the item is thrown out instead.
    pub(crate) fn dispense_boat(&mut self, pos: Pos, facing: Dir, st: &Stack) -> bool {
        let front = pos.offset(facing);
        let y_offset = if self.water_here(front).is_some() {
            1.0
        } else if self.is_air(self.get(front)) && self.water_here(front.below()).is_some() {
            0.0
        } else {
            return false;
        };
        let step = Pos::new(0, 0, 0).offset(facing);
        let just_outside = 0.5625 + (WIDTH / 2.0) as f64;
        let c = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
        let at = [
            c[0] + step.x as f64 * just_outside,
            c[1] + step.y as f64 * 1.125f32 as f64 + y_offset,
            c[2] + step.z as f64 * just_outside,
        ];
        let i = self.add_entity(EntityKind::Boat(Box::new(Boat::new(&st.item))), at, [0.0; 3]);
        self.apply_stack_config(i, st);
        self.boat_mut_at(i).y_rot = crate::boat::to_y_rot(facing);
        true
    }
}

/// `Direction.toYRot`: up and down, whose horizontal index is -1, come out as east.
pub(crate) fn to_y_rot(d: Dir) -> f32 {
    match d {
        Dir::South => 0.0,
        Dir::West => 90.0,
        Dir::North => 180.0,
        Dir::East | Dir::Up | Dir::Down => 270.0,
    }
}

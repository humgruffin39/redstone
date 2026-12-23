//! Minecarts: `AbstractMinecart` with the way it moves (`OldMinecartBehavior` here, and
//! `NewMinecartBehavior`, for worlds with the `minecart_improvements` experiment, in
//! [`improved`]), and its subclasses: the
//! plain minecart, chest and hopper minecarts (`AbstractMinecartContainer`, `MinecartHopper`),
//! the furnace minecart, the TNT minecart, the spawner minecart and the command block minecart.
//! Also how they are put on rails (`MinecartItem.useOn`, `MinecartDispenseItemBehavior`) and what
//! detector rails read of them.

mod improved;

use crate::Sim;
use crate::blocks::P;
use crate::entity::{EntityKind, cell, len_sqr};
use crate::items::Cont;
use crate::vibration::{Context, GameEvent, Source};
use crate::world::{Inventory, Stack};
use rdk_core::data::StateId;
use rdk_core::nbt::Nbt;
use rdk_core::{Dir, Pos};

/// Which minecart an entity is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CartKind {
    Minecart,
    Chest,
    Furnace,
    Tnt,
    Hopper,
    Spawner,
    CommandBlock,
}

impl CartKind {
    const ALL: [CartKind; 7] = [
        CartKind::Minecart,
        CartKind::Chest,
        CartKind::Furnace,
        CartKind::Tnt,
        CartKind::Hopper,
        CartKind::Spawner,
        CartKind::CommandBlock,
    ];

    /// `VehicleEntity.getDropItem`: the spawner and command block minecarts drop a plain one.
    pub fn drop_item(self) -> &'static str {
        match self {
            CartKind::Spawner | CartKind::CommandBlock => "minecraft:minecart",
            k => k.id(),
        }
    }

    /// The entity type's id.
    pub fn id(self) -> &'static str {
        match self {
            CartKind::Minecart => "minecraft:minecart",
            CartKind::Chest => "minecraft:chest_minecart",
            CartKind::Furnace => "minecraft:furnace_minecart",
            CartKind::Tnt => "minecraft:tnt_minecart",
            CartKind::Hopper => "minecraft:hopper_minecart",
            CartKind::Spawner => "minecraft:spawner_minecart",
            CartKind::CommandBlock => "minecraft:command_block_minecart",
        }
    }

    /// The minecart an entity type id names.
    pub fn from_id(id: &str) -> Option<CartKind> {
        let full = if id.contains(':') { id.to_string() } else { format!("minecraft:{id}") };
        CartKind::ALL.into_iter().find(|k| k.id() == full)
    }

    /// The minecart a `MinecartItem` makes: each has the entity type's own id, and there is no
    /// spawner minecart item.
    fn from_item(item: &str) -> Option<CartKind> {
        CartKind::from_id(item).filter(|&k| k != CartKind::Spawner)
    }

    /// `getContainerSize` of the container minecarts.
    fn container_size(self) -> usize {
        match self {
            CartKind::Chest => 27,
            CartKind::Hopper => 5,
            _ => 0,
        }
    }

    /// `isFurnace`.
    fn is_furnace(self) -> bool {
        self == CartKind::Furnace
    }
}

/// What a minecart keeps beside what every entity has.
#[derive(Clone, Debug)]
pub struct Cart {
    pub kind: CartKind,
    /// `AbstractMinecartContainer.itemStacks`; no slots for the minecarts that hold nothing.
    pub items: Inventory,
    /// `AbstractMinecartContainer.lootTable` and `lootTableSeed`, until something reads its slots.
    pub loot: Option<(String, i64)>,
    /// `onRails`.
    pub on_rails: bool,
    /// `flipped`.
    pub flipped: bool,
    /// `yRot`, and `yRotO` from the start of the tick.
    pub y_rot: f32,
    y_rot_o: f32,
    /// `MinecartHopper.enabled` and `consumedItemThisFrame`.
    pub enabled: bool,
    consumed: bool,
    /// `MinecartFurnace.fuel`, `push` and the synced `hasFuel`.
    pub fuel: i32,
    pub push: [f64; 3],
    has_fuel: bool,
    /// `MinecartTNT.fuse`, `explosionPowerBase` and `explosionSpeedFactor`.
    pub fuse: i32,
    pub explosion_power: f32,
    pub explosion_speed_factor: f32,
    /// `MinecartTNT.ignitionSource`: once lit by damage, who dealt it, if anyone.
    ignition: Option<Option<u64>>,
    /// `MinecartCommandBlock`: its `BaseCommandBlock`'s command, `successCount`, `lastExecution`
    /// and `updateLastExecution`, and the minecart's `lastActivated`.
    pub command: String,
    pub success_count: i32,
    pub last_execution: i64,
    pub update_last_execution: bool,
    last_activated: i32,
    /// `MinecartSpawner.spawner`: its `BaseSpawner`'s saved data (`Delay`, `SpawnData`...).
    pub spawner: Nbt,
    /// `VehicleEntity`'s synced `DATA_ID_DAMAGE`, `DATA_ID_HURT` and `DATA_ID_HURTDIR`.
    pub damage: f32,
    pub hurt_time: i32,
    hurt_dir: i32,
}

impl Cart {
    /// A minecart as its constructor leaves it.
    fn new(kind: CartKind) -> Cart {
        Cart {
            kind,
            items: Inventory::new(kind.container_size()),
            loot: None,
            on_rails: false,
            flipped: false,
            y_rot: 0.0,
            y_rot_o: 0.0,
            enabled: true,
            consumed: false,
            fuel: 0,
            push: [0.0; 3],
            has_fuel: false,
            fuse: -1,
            explosion_power: 4.0,
            explosion_speed_factor: 1.0,
            ignition: None,
            command: String::new(),
            success_count: 0,
            last_execution: -1,
            update_last_execution: true,
            last_activated: 0,
            spawner: Nbt::Compound(Default::default()),
            damage: 0.0,
            hurt_time: 0,
            hurt_dir: 1,
        }
    }

    /// `setYRot` and `yRotO`, as `Entity.load` leaves them.
    pub(crate) fn set_y_rot(&mut self, y_rot: f32) {
        self.y_rot = y_rot;
        self.y_rot_o = y_rot;
    }

    /// `readAdditionalSaveData` of each kind of minecart; `slots` fills the slots and `loot` is
    /// the loot table saved. Returns the keys read.
    pub(crate) fn read(
        &mut self,
        input: &crate::load::Input,
        slots: impl Fn(&mut Inventory),
        loot: Option<(String, i64)>,
    ) -> Vec<&'static str> {
        self.flipped = input.flag("FlippedRotation");
        let mut read = vec!["FlippedRotation"];
        match self.kind {
            CartKind::Minecart => {}
            CartKind::Chest | CartKind::Hopper => {
                slots(&mut self.items);
                self.loot = loot;
                read.extend(["Items", "LootTable", "LootTableSeed"]);
                if self.kind == CartKind::Hopper {
                    self.enabled = input.flag_or("Enabled", true);
                    read.push("Enabled");
                }
            }
            CartKind::Furnace => {
                self.push = [input.number("PushX").unwrap_or(0.0), 0.0, input.number("PushZ").unwrap_or(0.0)];
                self.fuel = input.short_or("Fuel", 0);
                read.extend(["PushX", "PushZ", "Fuel"]);
            }
            CartKind::Tnt => {
                self.fuse = input.int_or("fuse", -1);
                self.explosion_power = input.float_or("explosion_power", 4.0).clamp(0.0, 128.0);
                self.explosion_speed_factor = input.float_or("explosion_speed_factor", 1.0).clamp(0.0, 128.0);
                read.extend(["fuse", "explosion_power", "explosion_speed_factor"]);
            }
            CartKind::Spawner => {
                const KEYS: [&str; 9] = [
                    "Delay", "SpawnData", "SpawnPotentials", "MinSpawnDelay", "MaxSpawnDelay", "SpawnCount",
                    "MaxNearbyEntities", "RequiredPlayerRange", "SpawnRange",
                ];
                let kept = input.0.iter().filter(|(k, _)| KEYS.contains(&k.as_str()));
                self.spawner = Nbt::Compound(kept.map(|(k, v)| (k.clone(), v.clone())).collect());
                read.extend(KEYS);
            }
            CartKind::CommandBlock => {
                let command = input.text("Command").unwrap_or_default().to_string();
                // A command that `DATA_ID_COMMAND_NAME` did not hold goes through `setCommand`.
                let same = command == self.command;
                self.success_count = if same { input.int_or("SuccessCount", 0) } else { 0 };
                self.command = command;
                self.update_last_execution = input.flag_or("UpdateLastExecution", true);
                self.last_execution =
                    input.long("LastExecution").filter(|_| self.update_last_execution).unwrap_or(-1);
                read.extend(["Command", "SuccessCount", "UpdateLastExecution", "LastExecution"]);
            }
        }
        read
    }

    /// `addAdditionalSaveData` of each kind of minecart.
    pub(crate) fn save(&self, m: &mut crate::load::Map) {
        let mut put = |k: &str, v: Nbt| _ = m.insert(k.to_string(), v);
        put("FlippedRotation", Nbt::Byte(self.flipped as i8));
        match self.kind {
            CartKind::Minecart => {}
            CartKind::Chest | CartKind::Hopper => {
                if self.kind == CartKind::Hopper {
                    put("Enabled", Nbt::Byte(self.enabled as i8));
                }
                crate::saved::put_slots(m, &self.items, self.loot.as_ref());
            }
            CartKind::Furnace => {
                put("PushX", rdk_core::nbt::double(self.push[0]));
                put("PushZ", rdk_core::nbt::double(self.push[2]));
                put("Fuel", Nbt::Short(self.fuel as i16));
            }
            CartKind::Tnt => {
                put("fuse", Nbt::Int(self.fuse));
                if self.explosion_power != 4.0 {
                    put("explosion_power", rdk_core::nbt::float(self.explosion_power));
                }
                if self.explosion_speed_factor != 1.0 {
                    put("explosion_speed_factor", rdk_core::nbt::float(self.explosion_speed_factor));
                }
            }
            CartKind::Spawner => {
                if let Nbt::Compound(s) = &self.spawner {
                    m.extend(s.iter().map(|(k, v)| (k.clone(), v.clone())));
                }
            }
            CartKind::CommandBlock => {
                put("Command", Nbt::String(self.command.clone()));
                put("SuccessCount", Nbt::Int(self.success_count));
                put("UpdateLastExecution", Nbt::Byte(self.update_last_execution as i8));
                // `BaseCommandBlock.save`: only -1 stands for never having run.
                if self.update_last_execution && self.last_execution != -1 {
                    put("LastExecution", Nbt::Long(self.last_execution));
                }
            }
        }
    }
}

/// `AbstractMinecart.EXITS`: the two ends of each rail shape, as steps from the rail's block.
fn exits(shape: &str) -> ([i32; 3], [i32; 3]) {
    let (w, e, n, s) = ([-1, 0, 0], [1, 0, 0], [0, 0, -1], [0, 0, 1]);
    match shape {
        "east_west" => (w, e),
        "ascending_east" => ([-1, -1, 0], e),
        "ascending_west" => (w, [1, -1, 0]),
        "ascending_north" => (n, [0, -1, 1]),
        "ascending_south" => ([0, -1, -1], s),
        "south_east" => (s, e),
        "south_west" => (s, w),
        "north_west" => (n, w),
        "north_east" => (n, e),
        _ => (n, s),
    }
}

/// `RailShape.isSlope`.
fn is_slope(shape: &str) -> bool {
    shape.starts_with("ascending")
}

/// `Mth.clamp` for doubles.
fn clamp(v: f64, min: f64, max: f64) -> f64 {
    if v < min { min } else { v.min(max) }
}

/// `Vec3.horizontalDistance`.
fn horizontal(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[2] * v[2]).sqrt()
}

/// `Vec3.normalize`.
fn normalize(v: [f64; 3]) -> [f64; 3] {
    let d = len_sqr(v).sqrt();
    if d < 1.0e-5f32 as f64 { [0.0; 3] } else { [v[0] / d, v[1] / d, v[2] / d] }
}

/// `Mth.wrapDegrees(float)`.
pub(crate) fn wrap_degrees(a: f32) -> f32 {
    let mut n = a % 360.0;
    if n >= 180.0 {
        n -= 360.0;
    }
    if n < -180.0 {
        n += 360.0;
    }
    n
}

/// `Mth.fastInvSqrt`.
fn fast_inv_sqrt(x: f64) -> f64 {
    let half = 0.5 * x;
    let i = 6910469410427058090i64.wrapping_sub((x.to_bits() as i64) >> 1);
    let x = f64::from_bits(i as u64);
    x * (1.5 - half * x * x)
}

/// `Mth.atan2`, the game's table-driven arctangent.
pub(crate) fn atan2(mut y: f64, mut x: f64) -> f64 {
    let d2 = x * x + y * y;
    if d2.is_nan() {
        return f64::NAN;
    }
    let neg_y = y < 0.0;
    if neg_y {
        y = -y;
    }
    let neg_x = x < 0.0;
    if neg_x {
        x = -x;
    }
    let steep = y > x;
    if steep {
        std::mem::swap(&mut x, &mut y);
    }
    let rinv = fast_inv_sqrt(d2);
    x *= rinv;
    y *= rinv;
    // `FRAC_BIAS`: adding it leaves y's 1/256ths in the low bits.
    let bias = f64::from_bits(4805340802404319232);
    let yp = bias + y;
    let index = yp.to_bits() as i32 as usize;
    let phi = f64::from_bits(ASIN_TAB[index]);
    let c_phi = f64::from_bits(COS_TAB[index]);
    let s_phi = yp - bias;
    let sd = y * c_phi - x * s_phi;
    let d = (6.0 + sd * sd) * sd * 0.16666666666666666;
    let mut theta = phi + d;
    if steep {
        theta = std::f64::consts::FRAC_PI_2 - theta;
    }
    if neg_x {
        theta = std::f64::consts::PI - theta;
    }
    if neg_y {
        theta = -theta;
    }
    theta
}

impl Sim {
    fn cart(&self, i: usize) -> &Cart {
        match &self.entities[i].kind {
            EntityKind::Minecart(c) => c,
            _ => unreachable!("not a minecart"),
        }
    }

    fn cart_mut(&mut self, i: usize) -> &mut Cart {
        match &mut self.entities[i].kind {
            EntityKind::Minecart(c) => c,
            _ => unreachable!("not a minecart"),
        }
    }

    fn is_cart(&self, i: usize) -> bool {
        matches!(self.entities[i].kind, EntityKind::Minecart(_))
    }

    /// The slots of a chest or hopper minecart.
    pub(crate) fn cart_inv(&self, i: usize) -> Option<&Inventory> {
        match &self.entities[i].kind {
            EntityKind::Minecart(c) if c.kind.container_size() > 0 => Some(&c.items),
            EntityKind::Boat(b) => b.items.as_ref(),
            _ => None,
        }
    }

    pub(crate) fn cart_inv_mut(&mut self, i: usize) -> Option<&mut Inventory> {
        match &mut self.entities[i].kind {
            EntityKind::Minecart(c) if c.kind.container_size() > 0 => Some(&mut c.items),
            EntityKind::Boat(b) => b.items.as_mut(),
            _ => None,
        }
    }

    fn rails_tag(&self, s: StateId) -> bool {
        self.p.info(s).has_tag("minecraft:rails")
    }

    /// The shape of a rail as `MinecartItem` and `MinecartDispenseItemBehavior` read it: north to
    /// south for a block in the rails tag that is no rail.
    fn shape_or_north_south(&self, s: StateId) -> String {
        if self.p.info(s).is_a("BaseRailBlock") { self.rail_shape(s).to_string() } else { "north_south".into() }
    }

    /// `AbstractMinecart.createMinecart` and `addFreshEntity`.
    fn create_minecart(&mut self, kind: CartKind, at: [f64; 3]) -> usize {
        let i = self.add_entity(EntityKind::Minecart(Box::new(Cart::new(kind))), at, [0.0; 3]);
        i
    }

    /// Puts a minecart where `/summon` would, with this speed; `id` is the entity type. Returns
    /// its entity id.
    pub fn summon_minecart(&mut self, id: &str, at: [f64; 3], vel: [f64; 3]) -> Option<u64> {
        let kind = CartKind::from_id(id)?;
        let i = self.create_minecart(kind, at);
        self.entities[i].vel = vel;
        Some(self.entities[i].uid)
    }

    /// The minecart with this entity id, to read or set what it holds.
    pub fn minecart_mut(&mut self, uid: u64) -> Option<&mut Cart> {
        self.entities.iter_mut().find(|e| e.uid == uid && e.alive).and_then(|e| match &mut e.kind {
            EntityKind::Minecart(c) => Some(&mut **c),
            _ => None,
        })
    }

    /// `MinecartItem.useOn`: a player puts a minecart of the item `item` on the rail at `pos`.
    /// Returns whether it did.
    pub fn use_minecart_item(&mut self, pos: Pos, item: &str) -> bool {
        self.use_minecart_stack(pos, &self.stack_of(item))
    }

    /// `MinecartItem.useOn` with the components of the stack `held`.
    pub(crate) fn use_minecart_stack(&mut self, pos: Pos, held: &Stack) -> bool {
        let s = self.get(pos);
        let Some(kind) = CartKind::from_item(&held.item) else { return false };
        if !self.rails_tag(s) {
            return false;
        }
        let shape = self.shape_or_north_south(s);
        let offset = if is_slope(&shape) { 0.5 } else { 0.0 };
        let at = [pos.x as f64 + 0.5, pos.y as f64 + 0.0625 + offset, pos.z as f64 + 0.5];
        let i = self.create_minecart(kind, at);
        self.apply_stack_config(i, held);
        if self.rules.minecart_improvements {
            self.adjust_to_rails_here(i);
            let b = self.entities[i].aabb();
            if self.entities_in(&b, |e| matches!(e.kind, EntityKind::Minecart(_))).iter().any(|&j| j != i) {
                // The game finds the other minecart before it adds this one.
                self.entities.remove(self.entities.len() - 1);
                return false;
            }
        }
        true
    }

    /// `MinecartDispenseItemBehavior.execute`: puts a minecart on the rail in front of the
    /// dispenser at `pos`, or on the rail just below an empty block in front. Returns false when
    /// there is no rail, and the item is then thrown out as `DefaultDispenseItemBehavior`.
    pub(crate) fn dispense_minecart(&mut self, pos: Pos, facing: Dir, st: &Stack) -> bool {
        let Some(kind) = CartKind::from_item(&st.item) else { return false };
        let step = Pos::new(0, 0, 0).offset(facing);
        let c = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
        let x = c[0] + step.x as f64 * 1.125;
        let y = c[1].floor() + step.y as f64;
        let z = c[2] + step.z as f64 * 1.125;
        let front = pos.offset(facing);
        let fs = self.get(front);
        let y_offset = if self.rails_tag(fs) {
            if is_slope(&self.shape_or_north_south(fs)) { 0.6 } else { 0.1 }
        } else {
            if !self.is_air(fs) {
                return false;
            }
            let below = self.get(front.below());
            if !self.rails_tag(below) {
                return false;
            }
            if facing != Dir::Down && is_slope(&self.shape_or_north_south(below)) { -0.4 } else { -0.9 }
        };
        let i = self.create_minecart(kind, [x, y + y_offset, z]);
        self.apply_stack_config(i, st);
        if self.rules.minecart_improvements {
            self.adjust_to_rails_here(i);
        }
        true
    }

    /// `MinecartFurnace.interact` with `addFuel`: a player standing at `from` feeds the furnace
    /// minecart one `item`, which pushes it away from the player. Returns whether it took it.
    pub fn fuel_furnace_minecart(&mut self, uid: u64, from: [f64; 3], item: &str) -> bool {
        let Some(i) = self.entities.iter().position(|e| e.uid == uid && e.alive) else { return false };
        if !self.is_cart(i) || self.cart(i).kind != CartKind::Furnace {
            return false;
        }
        let fuel = self.p.data.item(item).is_some_and(|it| it.has_tag("minecraft:furnace_minecart_fuel"));
        let p = self.entities[i].pos;
        let c = self.cart_mut(i);
        if !fuel || c.fuel + 3600 > 32000 {
            return false;
        }
        c.fuel += 3600;
        if c.fuel > 0 {
            c.push = [p[0] - from[0], 0.0, p[2] - from[2]];
        }
        true
    }

    /// `tick` of each minecart class, around `AbstractMinecart.tick`.
    pub(crate) fn minecart_tick(&mut self, i: usize) {
        // `setOldPosAndRot`, which runs before `tick`.
        let c = self.cart_mut(i);
        c.y_rot_o = c.y_rot;
        let kind = c.kind;
        if kind == CartKind::Hopper {
            c.consumed = false;
        }
        if !self.abstract_minecart_tick(i) {
            return;
        }
        match kind {
            CartKind::Furnace => self.furnace_cart_tick(i),
            CartKind::Tnt => self.tnt_cart_tick(i),
            CartKind::Hopper => self.hopper_cart_consume(i),
            // `MinecartSpawner.tick`: its spawner at the block it is in.
            CartKind::Spawner => {
                let (uid, pos) = (self.entities[i].uid, self.entities[i].block_pos());
                self.base_spawner_tick(crate::spawner::Host::Cart(uid), pos);
            }
            // A command block minecart and a plain minecart only add what players see.
            _ => {}
        }
    }

    /// `AbstractMinecart.tick`. False when the minecart fell out of the world.
    fn abstract_minecart_tick(&mut self, i: usize) -> bool {
        // `hurtTime` and `damage` count down.
        let c = self.cart_mut(i);
        if c.hurt_time > 0 {
            c.hurt_time -= 1;
        }
        if c.damage > 0.0 {
            c.damage -= 1.0;
        }
        // `checkBelowWorld`.
        if self.entities[i].pos[1] < (self.min_y() - 64) as f64 {
            self.minecart_remove(i);
            return false;
        }
        // `computeSpeed` runs in `common_tick`.
        self.handle_portal(i);
        if self.entities[i].is_gone() {
            return false;
        }
        if self.rules.minecart_improvements {
            self.new_behavior_tick(i);
        } else {
            self.old_behavior_tick(i);
        }
        if !self.entities[i].alive && self.cart(i).kind != CartKind::Tnt {
            return false;
        }
        // `updateFluidInteraction`, which splashes on entering water.
        self.fluid_interaction(i);
        if self.entities[i].in_lava > 0.0 {
            // `lavaIgnite`: a minecart never burns down, as it never runs `baseTick`.
            let e = &mut self.entities[i];
            e.fire = e.fire.max(300);
            // `lavaHurt`, which also draws the hurt sound's pitch from the minecart's generator.
            self.hurt(i, "minecraft:lava", 4.0);
            self.entities[i].fall_distance *= 0.5;
        }
        self.entities[i].first_tick = false;
        true
    }

    /// `OldMinecartBehavior.tick` on the server.
    fn old_behavior_tick(&mut self, i: usize) {
        self.minecart_gravity(i);
        let pos = self.current_block_pos_or_rail_below(i);
        let state = self.get(pos);
        let on_rails = self.is_rail(state);
        self.cart_mut(i).on_rails = on_rails;
        if on_rails {
            self.move_along_track(i);
            if self.p.info(state).id == "minecraft:activator_rail" {
                self.activate_minecart(i, self.p.flag(state, P::Powered));
            }
        } else {
            self.come_off_track(i);
        }
        self.minecart_moved(i);
        self.entities[i].rot[1] = 0.0;
        let e = &self.entities[i];
        let x_diff = e.old_pos[0] - e.pos[0];
        let z_diff = e.old_pos[2] - e.pos[2];
        let c = self.cart_mut(i);
        if x_diff * x_diff + z_diff * z_diff > 0.001 {
            c.y_rot = (atan2(z_diff, x_diff) * 180.0 / std::f64::consts::PI) as f32;
            if c.flipped {
                c.y_rot += 180.0;
            }
        }
        let rot_diff = wrap_degrees(c.y_rot - c.y_rot_o) as f64;
        if !(-170.0..170.0).contains(&rot_diff) {
            c.y_rot += 180.0;
            c.flipped = !c.flipped;
        }
        c.y_rot %= 360.0;
        self.push_and_pickup_entities(i);
    }

    /// `Entity.applyGravity`.
    fn minecart_gravity(&mut self, i: usize) {
        let g = self.entities[i].gravity();
        if g != 0.0 {
            self.entities[i].vel[1] += -g;
        }
    }

    /// `AbstractMinecart.getCurrentBlockPosOrRailBelow`.
    fn current_block_pos_or_rail_below(&self, i: usize) -> Pos {
        let p = self.entities[i].pos;
        let (x, mut y, z) = (cell(p[0]), cell(p[1]), cell(p[2]));
        if self.rules.minecart_improvements {
            // Only a minecart about as low as one sits on a rail takes the block below for its.
            let low = cell(p[1] - 0.1 - 1.0e-5f32 as f64);
            if self.rails_tag(self.get(Pos::new(x, low, z))) {
                y = low;
            }
        } else if self.rails_tag(self.get(Pos::new(x, y - 1, z))) {
            y -= 1;
        }
        Pos::new(x, y, z)
    }

    /// `getMaxSpeed`: the furnace minecart's is lower.
    fn cart_max_speed(&self, i: usize) -> f64 {
        let water = self.is_in_water(i);
        let base = if self.rules.minecart_improvements {
            self.rules.max_minecart_speed as f64 * if water { 0.5 } else { 1.0 } / 20.0
        } else if water {
            0.2
        } else {
            0.4
        };
        if self.cart(i).kind.is_furnace() { if water { base * 0.75 } else { base * 0.5 } } else { base }
    }

    /// `applyNaturalSlowdown` of each minecart class.
    fn natural_slowdown(&mut self, i: usize, v: [f64; 3]) -> [f64; 3] {
        let water = self.is_in_water(i);
        let vehicle = !self.entities[i].passengers.is_empty();
        let kind = self.cart(i).kind;
        let alone = if self.rules.minecart_improvements { 0.975 } else { 0.96 };
        let base = |v: [f64; 3]| {
            // `AbstractMinecart.applyNaturalSlowdown`, slowing less with a rider
            // (`getSlowdownFactor`).
            let f = if vehicle { 0.997 } else { alone };
            let n = [v[0] * f, v[1] * 0.0, v[2] * f];
            let w = 0.95f32 as f64;
            if water { [n[0] * w, n[1] * w, n[2] * w] } else { n }
        };
        match kind {
            CartKind::Chest | CartKind::Hopper => {
                // `AbstractMinecartContainer.applyNaturalSlowdown`: the fuller, the slower,
                // unless its loot is not rolled yet.
                let mut keep = 0.98f32;
                if self.cart(i).loot.is_none() {
                    let emptiness = 15 - self.cart_signal(i);
                    keep += emptiness as f32 * 0.001f32;
                }
                if water {
                    keep *= 0.95f32;
                }
                [v[0] * keep as f64, v[1] * 0.0, v[2] * keep as f64]
            }
            CartKind::Furnace => {
                let push = self.cart(i).push;
                let n = if len_sqr(push) > 1.0e-7 {
                    let push = new_push_along(push, v);
                    self.cart_mut(i).push = push;
                    let n = [v[0] * 0.8 + push[0], v[1] * 0.0 + push[1], v[2] * 0.8 + push[2]];
                    if water { [n[0] * 0.1, n[1] * 0.1, n[2] * 0.1] } else { n }
                } else {
                    [v[0] * 0.98, v[1] * 0.0, v[2] * 0.98]
                };
                base(n)
            }
            _ => base(v),
        }
    }

    /// `AbstractMinecart.move`, by itself or, with `piston`, pushed by a moving block: without
    /// the experiment `Entity.move`, then the blocks it is in act on it.
    pub(crate) fn minecart_move(&mut self, i: usize, delta: [f64; 3], piston: bool) {
        if self.rules.minecart_improvements {
            self.new_minecart_move(i, delta, piston);
        } else {
            let old = self.entities[i].pos;
            self.entity_move_by(i, delta, piston);
            self.minecart_moved(i);
            // The blocks it stands on have felt the fall up to this move already.
            let at = self.on_pos(i, 0.2f32 as f64);
            let e = &self.entities[i];
            self.update_fall(i, e.pos[1] - old[1], e.on_ground, self.get(at), at);
        }
    }

    /// `AbstractMinecart.applyEffectsFromBlocks()` without the experiment: only the blocks where
    /// the minecart is now act on it, and its recorded moves are forgotten.
    fn minecart_moved(&mut self, i: usize) {
        let at = self.entities[i].pos;
        self.apply_effects_between(i, at, at);
        self.entities[i].moves.clear();
    }

    /// `OldMinecartBehavior.moveAlongTrack`.
    fn move_along_track(&mut self, i: usize) {
        let pos = self.current_block_pos_or_rail_below(i);
        let state = self.get(pos);
        self.entities[i].fall_distance = 0.0;
        let [x, y, z] = self.entities[i].pos;
        let old_pos = self.track_pos(x, y, z);
        let mut y = pos.y as f64;
        let mut power_track = false;
        let mut halt_track = false;
        if self.p.info(state).id == "minecraft:powered_rail" {
            power_track = self.p.flag(state, P::Powered);
            halt_track = !power_track;
        }
        let mut slide = 0.0078125;
        if self.is_in_water(i) {
            slide *= 0.2;
        }
        let shape = self.rail_shape(state).to_string();
        let v = &mut self.entities[i].vel;
        match shape.as_str() {
            "ascending_east" => v[0] += -slide,
            "ascending_west" => v[0] += slide,
            "ascending_north" => v[2] += slide,
            "ascending_south" => v[2] += -slide,
            _ => {}
        }
        if is_slope(&shape) {
            y += 1.0;
        }
        let m = *v;
        let (e0, e1) = exits(&shape);
        let mut xd = (e1[0] - e0[0]) as f64;
        let mut zd = (e1[2] - e0[2]) as f64;
        let length = (xd * xd + zd * zd).sqrt();
        if m[0] * xd + m[2] * zd < 0.0 {
            xd = -xd;
            zd = -zd;
        }
        let pow = 2.0f64.min(horizontal(m));
        *v = [pow * xd / length, m[1], pow * zd / length];
        // `getLastClientMoveIntent` of a player in it, which gets a slow minecart going, over an
        // unpowered powered rail too.
        let rider = self.entities[i].passengers.first().and_then(|&u| self.index_of(u));
        if let Some(intent) = rider.filter(|&p| self.is_player(p)).map(|p| self.move_intent(p))
            && len_sqr(intent) > 0.0
        {
            let v = &mut self.entities[i].vel;
            if v[0] * v[0] + v[2] * v[2] < 0.01 {
                *v = [v[0] + intent[0] * 0.001, v[1] + 0.0, v[2] + intent[2] * 0.001];
                halt_track = false;
            }
        }
        if halt_track {
            let v = &mut self.entities[i].vel;
            let m = *v;
            *v = if horizontal(m) < 0.03 { [0.0; 3] } else { [m[0] * 0.5, m[1] * 0.0, m[2] * 0.5] };
        }
        let (px, pz) = (pos.x as f64, pos.z as f64);
        let x0 = px + 0.5 + e0[0] as f64 * 0.5;
        let z0 = pz + 0.5 + e0[2] as f64 * 0.5;
        let x1 = px + 0.5 + e1[0] as f64 * 0.5;
        let z1 = pz + 0.5 + e1[2] as f64 * 0.5;
        let (xd, zd) = (x1 - x0, z1 - z0);
        let progress = if xd == 0.0 {
            z - pz
        } else if zd == 0.0 {
            x - px
        } else {
            ((x - x0) * xd + (z - z0) * zd) * 2.0
        };
        self.set_entity_pos(i, [x0 + xd * progress, y, z0 + zd * progress]);
        // Slower with a rider.
        let scale = if self.entities[i].passengers.is_empty() { 1.0 } else { 0.75 };
        let max = self.cart_max_speed(i);
        let m = self.entities[i].vel;
        self.minecart_move(i, [clamp(scale * m[0], -max, max), 0.0, clamp(scale * m[2], -max, max)], false);
        let p = self.entities[i].pos;
        let (fx, fz) = (cell(p[0]) - pos.x, cell(p[2]) - pos.z);
        if e0[1] != 0 && fx == e0[0] && fz == e0[2] {
            self.set_entity_pos(i, [p[0], p[1] + e0[1] as f64, p[2]]);
        } else if e1[1] != 0 && fx == e1[0] && fz == e1[2] {
            self.set_entity_pos(i, [p[0], p[1] + e1[1] as f64, p[2]]);
        }
        let slowed = self.natural_slowdown(i, self.entities[i].vel);
        self.entities[i].vel = slowed;
        let p = self.entities[i].pos;
        let new_pos = self.track_pos(p[0], p[1], p[2]);
        if let (Some(new_pos), Some(old_pos)) = (new_pos, old_pos) {
            let speed = (old_pos[1] - new_pos[1]) * 0.05;
            let v = self.entities[i].vel;
            let other = horizontal(v);
            if other > 0.0 {
                let f = (other + speed) / other;
                self.entities[i].vel = [v[0] * f, v[1] * 1.0, v[2] * f];
            }
            self.set_entity_pos(i, [p[0], new_pos[1], p[2]]);
        }
        let p = self.entities[i].pos;
        let (xn, zn) = (cell(p[0]), cell(p[2]));
        if xn != pos.x || zn != pos.z {
            let v = self.entities[i].vel;
            let other = horizontal(v);
            self.entities[i].vel = [other * (xn - pos.x) as f64, v[1], other * (zn - pos.z) as f64];
        }
        if power_track {
            let v = self.entities[i].vel;
            let speed = horizontal(v);
            if speed > 0.01 {
                self.entities[i].vel = [v[0] + v[0] / speed * 0.06, v[1] + 0.0, v[2] + v[2] / speed * 0.06];
            } else {
                let (mut dx, mut dz) = (v[0], v[2]);
                let conductor = |at: Pos| self.conductor_at(at);
                if shape == "east_west" {
                    if conductor(pos.offset(Dir::West)) {
                        dx = 0.02;
                    } else if conductor(pos.offset(Dir::East)) {
                        dx = -0.02;
                    }
                } else {
                    if shape != "north_south" {
                        return;
                    }
                    if conductor(pos.offset(Dir::North)) {
                        dz = 0.02;
                    } else if conductor(pos.offset(Dir::South)) {
                        dz = -0.02;
                    }
                }
                self.entities[i].vel = [dx, v[1], dz];
            }
        }
    }

    /// `OldMinecartBehavior.getPos`: the point on the rail at or below `(x, y, z)` that a
    /// minecart there sits at, or `None` off rails.
    fn track_pos(&self, x: f64, y: f64, z: f64) -> Option<[f64; 3]> {
        let (xt, mut yt, zt) = (cell(x), cell(y), cell(z));
        if self.rails_tag(self.get(Pos::new(xt, yt - 1, zt))) {
            yt -= 1;
        }
        let s = self.get(Pos::new(xt, yt, zt));
        if !self.is_rail(s) {
            return None;
        }
        let (e0, e1) = exits(self.rail_shape(s));
        let (fx, fy, fz) = (xt as f64, yt as f64, zt as f64);
        let x0 = fx + 0.5 + e0[0] as f64 * 0.5;
        let y0 = fy + 0.0625 + e0[1] as f64 * 0.5;
        let z0 = fz + 0.5 + e0[2] as f64 * 0.5;
        let x1 = fx + 0.5 + e1[0] as f64 * 0.5;
        let y1 = fy + 0.0625 + e1[1] as f64 * 0.5;
        let z1 = fz + 0.5 + e1[2] as f64 * 0.5;
        let (xd, yd, zd) = (x1 - x0, (y1 - y0) * 2.0, z1 - z0);
        let progress = if xd == 0.0 {
            z - fz
        } else if zd == 0.0 {
            x - fx
        } else {
            ((x - x0) * xd + (z - z0) * zd) * 2.0
        };
        let mut y = y0 + yd * progress;
        if yd < 0.0 {
            y += 1.0;
        } else if yd > 0.0 {
            y += 0.5;
        }
        Some([x0 + xd * progress, y, z0 + zd * progress])
    }

    /// `AbstractMinecart.comeOffTrack`.
    fn come_off_track(&mut self, i: usize) {
        let max = self.cart_max_speed(i);
        let v = self.entities[i].vel;
        let mut v = [clamp(v[0], -max, max), v[1], clamp(v[2], -max, max)];
        if self.entities[i].on_ground {
            v = [v[0] * 0.5, v[1] * 0.5, v[2] * 0.5];
        }
        self.entities[i].vel = v;
        self.minecart_move(i, v, false);
        if !self.entities[i].on_ground {
            // `getAirDrag`.
            let d = 0.95f32 as f64;
            let v = &mut self.entities[i].vel;
            *v = [v[0] * d, v[1] * d, v[2] * d];
        }
    }

    /// `activateMinecart` of each class, run by an activator rail under the minecart.
    fn activate_minecart(&mut self, i: usize, powered: bool) {
        match self.cart(i).kind {
            CartKind::Hopper => self.cart_mut(i).enabled = !powered,
            CartKind::Tnt => {
                if powered && self.cart(i).fuse < 0 {
                    self.prime_fuse(i, None);
                }
            }
            CartKind::CommandBlock => {
                let ticks = self.entities[i].ticks as i32;
                if powered && ticks - self.cart(i).last_activated >= 4 {
                    self.cart_perform_command(i);
                    self.cart_mut(i).last_activated = ticks;
                }
            }
            // `Minecart.activateMinecart` throws its riders out and shakes it, which leaves it
            // damaged enough for the next hit to break it.
            CartKind::Minecart if powered => {
                self.eject_passengers(i);
                let c = self.cart_mut(i);
                if c.hurt_time == 0 {
                    c.hurt_dir = -c.hurt_dir;
                    c.hurt_time = 10;
                    c.damage = 50.0;
                }
            }
            // The others do nothing.
            _ => {}
        }
    }

    /// `OldMinecartBehavior.pushAndPickupEntities`: a plain minecart moving fast enough picks up
    /// what it can carry (anything pushable but a player, an iron golem or a minecart, boats too)
    /// and pushes the rest it touches; any other pushes only minecarts, whatever their team.
    fn push_and_pickup_entities(&mut self, i: usize) {
        let b = self.entities[i].aabb();
        let r = 0.2f32 as f64;
        let hitbox = [b[0] - r, b[1], b[2] - r, b[3] + r, b[4], b[5] + r];
        let v = self.entities[i].vel;
        if self.cart(i).kind == CartKind::Minecart && v[0] * v[0] + v[2] * v[2] >= 0.01 {
            for j in self.entities_in(&hitbox, |e| self.pushable(e)) {
                if j == i || self.entities[i].is_gone() || !self.teams_push(i, j) {
                    continue;
                }
                let carry = !matches!(self.entities[j].kind, EntityKind::Minecart(_))
                    && !self.is_player(j)
                    && self.entity_type_id(j) != "minecraft:iron_golem"
                    && self.entities[i].passengers.is_empty()
                    && self.entities[j].vehicle.is_none();
                if carry {
                    self.entity_start_riding(j, i, false);
                } else {
                    self.entity_pushed_by(j, i);
                }
            }
            return;
        }
        let uid = self.entities[i].uid;
        let found = self.entities_in(&hitbox, |e| matches!(e.kind, EntityKind::Minecart(_)) && self.pushable(e));
        for j in found {
            if j != i && self.entities[j].vehicle != Some(uid) {
                self.minecart_push(j, i);
            }
        }
    }

    /// `AbstractMinecart.push(Entity)`: minecart `this` is pushed by entity `by`; a minecart
    /// pushes back through `pushOtherMinecart`, anything else is shoved a quarter as hard.
    pub(crate) fn minecart_push(&mut self, this: usize, by: usize) {
        let by_uid = self.entities[by].uid;
        if self.entities[this].passengers.contains(&by_uid) {
            return;
        }
        if self.entities[by].no_physics || self.entities[this].no_physics {
            return;
        }
        let (t, e) = (self.entities[this].pos, self.entities[by].pos);
        let mut xa = e[0] - t[0];
        let mut za = e[2] - t[2];
        let mut dd = xa * xa + za * za;
        if dd < 1.0e-4f32 as f64 {
            return;
        }
        dd = dd.sqrt();
        xa /= dd;
        za /= dd;
        let pow = (1.0 / dd).min(1.0);
        xa *= pow;
        za *= pow;
        xa *= 0.1f32 as f64;
        za *= 0.1f32 as f64;
        xa *= 0.5;
        za *= 0.5;
        if matches!(self.entities[by].kind, EntityKind::Minecart(_)) {
            self.push_other_minecart(this, by, xa, za);
        } else {
            self.entity_push_by(this, [-xa, 0.0, -za]);
            self.entity_push_by(by, [xa / 4.0, 0.0, za / 4.0]);
        }
    }

    /// `AbstractMinecart.pushOtherMinecart`: a furnace minecart takes the lead. Without the
    /// experiment only a minecart facing the other along its length is pushed.
    fn push_other_minecart(&mut self, this: usize, other: usize, xa: f64, za: f64) {
        let (t, o) = (self.entities[this].pos, self.entities[other].pos);
        let dir = normalize([o[0] - t[0], 0.0, o[2] - t[2]]);
        let yaw = self.cart(this).y_rot * (std::f64::consts::PI / 180.0) as f32;
        let facing = normalize([crate::placing::cos(yaw as f64) as f64, 0.0, crate::placing::sin(yaw as f64) as f64]);
        let dot = (dir[0] * facing[0] + dir[1] * facing[1] + dir[2] * facing[2]).abs();
        if dot < 0.8f32 as f64 && !self.rules.minecart_improvements {
            return;
        }
        let m = self.entities[this].vel;
        let em = self.entities[other].vel;
        let (this_furnace, other_furnace) = (self.cart(this).kind.is_furnace(), self.cart(other).kind.is_furnace());
        if other_furnace && !this_furnace {
            self.entities[this].vel = [m[0] * 0.2 + (em[0] - xa), m[1] * 1.0 + 0.0, m[2] * 0.2 + (em[2] - za)];
            self.entities[other].vel = [em[0] * 0.95, em[1] * 1.0, em[2] * 0.95];
        } else if !other_furnace && this_furnace {
            self.entities[other].vel = [em[0] * 0.2 + (m[0] + xa), em[1] * 1.0 + 0.0, em[2] * 0.2 + (m[2] + za)];
            self.entities[this].vel = [m[0] * 0.95, m[1] * 1.0, m[2] * 0.95];
        } else {
            let xdd = (em[0] + m[0]) / 2.0;
            let zdd = (em[2] + m[2]) / 2.0;
            self.entities[this].vel = [m[0] * 0.2 + (xdd - xa), m[1] * 1.0 + 0.0, m[2] * 0.2 + (zdd - za)];
            self.entities[other].vel = [em[0] * 0.2 + (xdd + xa), em[1] * 1.0 + 0.0, em[2] * 0.2 + (zdd + za)];
        }
    }

    /// The server half of `MinecartFurnace.tick`: the fuel burns down.
    fn furnace_cart_tick(&mut self, i: usize) {
        let c = self.cart_mut(i);
        if c.fuel > 0 {
            c.fuel -= 1;
        }
        if c.fuel <= 0 {
            c.push = [0.0; 3];
        }
        c.has_fuel = c.fuel > 0;
        if c.has_fuel {
            // RANDOM: `this.random.nextInt(4) == 0` in `MinecartFurnace.tick`, which only decides
            // whether a smoke particle shows; drawn because the server draws it too.
            self.entities[i].random.next_int(4);
        }
    }

    /// `MinecartTNT.tick` after `AbstractMinecart.tick`: the fuse burns, and a fast minecart
    /// hitting a wall explodes.
    fn tnt_cart_tick(&mut self, i: usize) {
        let fuse = self.cart(i).fuse;
        if fuse > 0 {
            self.cart_mut(i).fuse -= 1;
        } else if fuse == 0 {
            let v = self.entities[i].vel;
            self.tnt_cart_explode(i, self.cart(i).ignition.flatten(), v[0] * v[0] + v[2] * v[2]);
        }
        if self.entities[i].horizontal_collision {
            let v = self.entities[i].vel;
            let speed_sqr = v[0] * v[0] + v[2] * v[2];
            if speed_sqr >= 0.01f32 as f64 {
                self.tnt_cart_explode(i, self.cart(i).ignition.flatten(), speed_sqr);
            }
        }
    }

    /// `VehicleEntity.hurtServer` of minecart `i`, with `MinecartTNT`'s: a burning arrow sets
    /// off a TNT minecart first. Each hit adds ten times the damage, which wears off a point a
    /// tick; past 40 it breaks, and a creative player's hit takes it away whatever the damage.
    pub(crate) fn minecart_hurt(&mut self, i: usize, src: &crate::living::DamageSource, amount: f32) -> bool {
        if !self.entities[i].alive {
            return true;
        }
        let uid = self.entities[i].uid;
        if self.cart(i).kind == CartKind::Tnt
            && let Some(d) = src.direct.and_then(|u| self.met(u))
            && matches!(self.entities[d].kind, EntityKind::Arrow { .. })
            && self.entities[d].fire > 0
        {
            let v = self.entities[d].vel;
            self.tnt_cart_explode(i, src.causing, v[0] * v[0] + v[1] * v[1] + v[2] * v[2]);
            if self.index_of(uid).is_none_or(|k| !self.entities[k].alive) {
                // `hurtServer` of a removed entity says it was hurt.
                return true;
            }
        }
        if self.kept_from_harm(i, src.kind, src.causing.map(Source::Entity)) {
            return false;
        }
        let c = self.cart_mut(i);
        c.hurt_dir = -c.hurt_dir;
        c.hurt_time = 10;
        c.damage += amount * 10.0;
        let damage = c.damage;
        let pos = self.entities[i].pos;
        let by = src.causing.map(Source::Entity);
        self.game_event(GameEvent::EntityDamage, pos, Context::of(by, None));
        let creative = src.causing.and_then(|u| self.met(u)).is_some_and(|p| self.is_player(p) && self.is_creative(p));
        // `shouldSourceDestroy`: what lights a TNT minecart destroys it, however little it hurts.
        let ignites = self.cart(i).kind == CartKind::Tnt && self.ignites_tnt_cart(src);
        if (creative || damage <= 40.0) && !ignites {
            if creative {
                // `discard`: gone without its item, though a container still spills.
                self.minecart_remove(i);
            }
        } else {
            self.minecart_destroy(i, src);
        }
        true
    }

    /// `MinecartTNT.damageSourceIgnitesTnt`.
    fn ignites_tnt_cart(&self, src: &crate::living::DamageSource) -> bool {
        match src.direct.and_then(|u| self.met(u)) {
            Some(d) if crate::projectile::is_projectile(&self.entities[d]) => self.entities[d].fire > 0,
            _ => src.is("minecraft:is_fire") || src.is("minecraft:is_explosion"),
        }
    }

    /// `VehicleEntity.destroy(level, source)`, with `MinecartTNT`'s: a TNT minecart moving or
    /// hit by fire or an explosion lights instead, its fuse drawn.
    fn minecart_destroy(&mut self, i: usize, src: &crate::living::DamageSource) {
        let kind = self.cart(i).kind;
        if kind == CartKind::Tnt {
            let v = self.entities[i].vel;
            let moving = v[0] * v[0] + v[2] * v[2] >= 0.01f32 as f64;
            if moving || self.ignites_tnt_cart(src) {
                if self.cart(i).fuse < 0 {
                    self.prime_fuse(i, Some(src.causing));
                    // RANDOM: `random.nextInt(20) + random.nextInt(20)` on the minecart's own
                    // generator, its fuse.
                    let r = &mut self.entities[i].random;
                    let fuse = r.next_int(20) + r.next_int(20);
                    self.cart_mut(i).fuse = fuse;
                    let p = self.entities[i].block_pos();
                    self.chance(p, "the fuse of a TNT minecart lit by breaking it is drawn by chance");
                }
                return;
            }
        }
        // `kill`: removed, which spills a container's slots, then `ENTITY_DIE`.
        let at = self.entities[i].pos;
        let container = self.minecart_remove(i);
        let uid = self.entities[i].uid;
        self.game_event(GameEvent::EntityDie, at, Context::of(Some(Source::Entity(uid)), None));
        if self.rule_on("entity_drops", true) {
            let id = kind.drop_item();
            let max = self.p.data.item(id).map_or(1, |it| it.max_stack);
            let st = Stack { item: id.to_string(), count: 1, max, components: None };
            self.spawn_item(at, self.with_entity_name(i, st), 10);
            // `chestVehicleDestroyed` finds the slots already empty, yet still draws for each.
            if let Some(n) = container {
                self.drop_contents(at, &Inventory::new(n));
            }
        }
    }

    /// `Entity.remove` with `AbstractMinecartContainer.remove`: a container spills its slots.
    /// Gives the container's size.
    pub(crate) fn minecart_remove(&mut self, i: usize) -> Option<usize> {
        self.unpack_vehicle_loot(i, None);
        let held = std::mem::replace(&mut self.cart_mut(i).items, Inventory::new(0));
        let n = held.items.len();
        self.remove_entity(i);
        if n == 0 {
            return None;
        }
        let at = self.entities[i].pos;
        self.drop_contents(at, &held);
        self.cart_mut(i).items = Inventory::new(n);
        Some(n)
    }

    /// `MinecartTNT.primeFuse(source)`, the source given as its `getEntity`: the first one is
    /// remembered as the cause of the explosion.
    fn prime_fuse(&mut self, i: usize, source: Option<Option<u64>>) {
        if self.tnt_explodes() {
            let c = self.cart_mut(i);
            c.fuse = 80;
            c.ignition = c.ignition.or(source);
        }
    }

    /// `MinecartTNT.explode`: the faster it goes, the stronger the blast, which is `causing`'s
    /// doing. The minecart is gone afterwards.
    fn tnt_cart_explode(&mut self, i: usize, causing: Option<u64>, speed_sqr: f64) {
        if !self.tnt_explodes() {
            if self.cart(i).fuse > -1 {
                self.remove_entity(i);
            }
            return;
        }
        let speed = speed_sqr.sqrt().min(5.0);
        // RANDOM: `this.random.nextDouble()` in `MinecartTNT.explode`, from the minecart's own
        // generator, for the explosion's power.
        let r = self.entities[i].random.next_double();
        let c = self.cart(i);
        let power = (c.explosion_power as f64 + c.explosion_speed_factor as f64 * r * 1.5 * speed) as f32;
        let at = self.entities[i].pos;
        let pos = self.entities[i].block_pos();
        if speed > 0.0 {
            self.chance(pos, "a TNT minecart's explosion power is drawn by chance");
        }
        self.explode_caused(Some(i), None, causing, None, at, power, false, crate::explosion::Interaction::Tnt);
        self.remove_entity(i);
    }

    /// `causeFallDamage` of a minecart: only a TNT minecart minds a fall of three blocks or more.
    pub(crate) fn minecart_fall_damage(&mut self, i: usize, fall: f64) {
        if self.cart(i).kind == CartKind::Tnt && fall >= 3.0 {
            let power = fall / 10.0;
            self.tnt_cart_explode(i, self.cart(i).ignition.flatten(), power * power);
        }
    }

    /// Counts one more success of the command block minecart `uid`.
    pub(crate) fn cart_add_success(&mut self, uid: u64) {
        if let Some(i) = self.index_of(uid) {
            let c = self.cart_mut(i);
            c.success_count = c.success_count.wrapping_add(1);
        }
    }

    /// `BaseCommandBlock.performCommand` for a command block minecart.
    fn cart_perform_command(&mut self, i: usize) {
        let time = self.time as i64;
        let pos = self.entities[i].block_pos();
        let enabled = self.game_rule("command_blocks_work") != Some("false");
        let c = self.cart_mut(i);
        if time == c.last_execution {
            return;
        }
        if crate::command::java_eq_ignore_case(&c.command, "Searge") {
            c.success_count = 1;
            return;
        }
        c.success_count = 0;
        let command = (enabled && !c.command.is_empty()).then(|| c.command.clone());
        let last = if c.update_last_execution { time } else { -1 };
        let uid = self.entities[i].uid;
        if let Some(command) = command {
            let mut source = crate::commands::Source::new(self.dimension(), self.entities[i].pos, 2, pos);
            source.rot = [self.entity_rot(i).1, self.entity_y_rot(i)];
            source.entity = Some(uid);
            source.callbacks.push(crate::commands::Callback::CartCount(uid));
            self.perform_prefixed_command(&command, source);
        }
        if let Some(i) = self.index_of(uid) {
            self.cart_mut(i).last_execution = last;
        }
    }

    /// `MinecartHopper.tryConsumeItems`.
    fn hopper_cart_consume(&mut self, i: usize) {
        let c = self.cart(i);
        if self.entities[i].alive && c.enabled && !c.consumed && self.hopper_cart_suck(i) {
            // `setChanged` does nothing for a minecart.
            self.cart_mut(i).consumed = true;
        }
    }

    /// `MinecartHopper.suckInItems`: `HopperBlockEntity.suckInItems` from half a block above the
    /// minecart, then any item touching the minecart's box widened by a quarter.
    fn hopper_cart_suck(&mut self, i: usize) -> bool {
        let me = Cont::Cart(i);
        let p = self.entities[i].pos;
        // `getLevelX`, `getLevelY` and `getLevelZ`.
        let (x, y, z) = (p[0], p[1] + 0.5, p[2]);
        let above = Pos::new(cell(x), cell(y + 1.0), cell(z));
        match self.container_at_point(above, [x, y + 1.0, z]) {
            Some(from) => {
                if self.take_from(me, from) {
                    return true;
                }
            }
            None => {
                // Not `isGridAligned`, so a block above never stops it. `SUCK_AABB` moved to the
                // minecart.
                let area = [x - 0.5, y - 0.5 + 0.6875, z - 0.5, x + 0.5, y - 0.5 + 2.0, z + 0.5];
                self.count_entity(crate::meter::Work::HopperSearch, i);
                for j in self.items_in(&area) {
                    if self.take_entity_into(me, j) {
                        return true;
                    }
                }
            }
        }
        let b = self.entities[i].aabb();
        let area = [b[0] - 0.25, b[1], b[2] - 0.25, b[3] + 0.25, b[4], b[5] + 0.25];
        self.count_entity(crate::meter::Work::HopperSearch, i);
        for j in self.items_in(&area) {
            if self.take_entity_into(me, j) {
                return true;
            }
        }
        false
    }

    /// `HopperBlockEntity.getEntityContainer`: a chest or hopper minecart in the block-sized box
    /// around `at`, picked at random when there are several.
    pub(crate) fn entity_container_at(&mut self, pos: Pos, at: [f64; 3]) -> Option<usize> {
        let area = [at[0] - 0.5, at[1] - 0.5, at[2] - 0.5, at[0] + 0.5, at[1] + 0.5, at[2] + 0.5];
        self.count_current(crate::meter::Work::ContainerSearch, pos, 1);
        let found = self.entities_in(&area, |e| match &e.kind {
            EntityKind::Minecart(c) => c.kind.container_size() > 0,
            EntityKind::Boat(b) => b.items.is_some(),
            _ => false,
        });
        if found.is_empty() {
            return None;
        }
        // RANDOM: `level.getRandom().nextInt(entities.size())` in
        // `HopperBlockEntity.getEntityContainer`, drawn even for one minecart.
        let k = self.random.next_int(found.len() as i32) as usize;
        if found.len() > 1 {
            self.chance(pos, "which of the container minecarts here is used is drawn by chance");
        }
        Some(found[k])
    }

    /// `AbstractContainerMenu.getRedstoneSignalFromContainer` for a container minecart.
    pub(crate) fn cart_signal(&self, i: usize) -> i32 {
        match self.cart_inv(i) {
            Some(inv) if !inv.items.is_empty() => {
                crate::signal::lerp_discrete(crate::signal::fill(inv) / inv.items.len() as f32)
            }
            _ => 0,
        }
    }

    /// `DetectorRailBlock.getInteractingMinecartOfType`: the minecarts in the middle of the
    /// detector rail's block, or only the chest and hopper minecarts there.
    pub(crate) fn detector_carts(&self, pos: Pos, containers: bool) -> Vec<usize> {
        let (x, y, z) = (pos.x as f64, pos.y as f64, pos.z as f64);
        let area = [x + 0.2, y, z + 0.2, x + 1.0 - 0.2, y + 1.0 - 0.2, z + 1.0 - 0.2];
        self.entities_in(&area, |e| match &e.kind {
            EntityKind::Minecart(c) => !containers || c.kind.container_size() > 0,
            _ => false,
        })
    }

    /// Rolls the loot of the container minecart whose slots `detector_analog` is about to read.
    pub(crate) fn detector_unpack_loot(&mut self, pos: Pos) {
        let s = self.get(pos);
        if self.p.kind(s) != crate::blocks::Kind::DetectorRail || !self.p.flag(s, P::Powered) {
            return;
        }
        let command = self.detector_carts(pos, false).iter().any(|&j| self.cart(j).kind == CartKind::CommandBlock);
        if !command && let Some(&j) = self.detector_carts(pos, true).first() {
            self.unpack_vehicle_loot(j, None);
        }
    }

    /// `DetectorRailBlock.getAnalogOutputSignal`: a powered detector rail gives a command block
    /// minecart's success count, or else how full a container minecart on it is.
    pub(crate) fn detector_analog(&self, s: StateId, pos: Pos) -> i32 {
        if !self.p.flag(s, P::Powered) {
            return 0;
        }
        let carts = self.detector_carts(pos, false);
        if let Some(&j) = carts.iter().find(|&&j| self.cart(j).kind == CartKind::CommandBlock) {
            return self.cart(j).success_count;
        }
        match self.detector_carts(pos, true).first() {
            Some(&j) => self.cart_signal(j),
            None => 0,
        }
    }
}

/// `MinecartFurnace.calculateNewPushAlong`: the push turns to follow the way the minecart goes.
fn new_push_along(push: [f64; 3], v: [f64; 3]) -> [f64; 3] {
    let hd = |a: [f64; 3]| a[0] * a[0] + a[2] * a[2];
    if !(hd(push) > 1.0e-4 && hd(v) > 0.001) {
        return push;
    }
    // `Vec3.projectedOn`.
    let onto = len_sqr(v);
    let projected = if onto == 0.0 {
        v
    } else {
        let d = push[0] * v[0] + push[1] * v[1] + push[2] * v[2];
        let s = [v[0] * d, v[1] * d, v[2] * d];
        let k = 1.0 / onto;
        [s[0] * k, s[1] * k, s[2] * k]
    };
    let n = normalize(projected);
    let l = len_sqr(push).sqrt();
    [n[0] * l, n[1] * l, n[2] * l]
}

/// `Mth.ASIN_TAB` and `Mth.COS_TAB`, as the game's `Math.asin` and `Math.cos` fill them: the
/// platform's own functions can be a last bit off, which would move the arctangent.
const ASIN_TAB: [u64; 257] = [
    0x0000000000000000,
    0x3f700002aaabdddf,
    0x3f80000aaabdde0c,
    0x3f8800240091cfda,
    0x3f90002aabdde94c,
    0x3f94005358ff0bd8,
    0x3f980090091d9024,
    0x3f9c00e4be5f0304,
    0x3fa000aabde0b9c8,
    0x3fa200f3229fdf2c,
    0x3fa4014d8ffaf8af,
    0x3fa601bc0922e634,
    0x3fa8024091fdb0a9,
    0x3faa02dd2f38ebf6,
    0x3fac0393e65c2c93,
    0x3fae0466bddb929c,
    0x3fb002abde953619,
    0x3fb103347666f892,
    0x3fb203ce2b380cd3,
    0x3fb3047a02794911,
    0x3fb405390240e6fd,
    0x3fb5060c31541da5,
    0x3fb606f49730ccc5,
    0x3fb707f33c173a99,
    0x3fb809092913e52e,
    0x3fb90a3768096840,
    0x3fba0b7f03ba78ac,
    0x3fbb0ce107d3f690,
    0x3fbc0e5e80f7172d,
    0x3fbd0ff87cc3a7a5,
    0x3fbe11b009e269b5,
    0x3fbf1386380f8b9a,
    0x3fc00abe0c129e1e,
    0x3fc08bc95e132e6f,
    0x3fc10ce59ba4a8c4,
    0x3fc18e134f0178af,
    0x3fc20f530308cc20,
    0x3fc290a543442d6a,
    0x3fc3120a9bed2f46,
    0x3fc3938399f32b5c,
    0x3fc41510cb011423,
    0x3fc496b2bd835ab9,
    0x3fc5186a00ade974,
    0x3fc59a37248233ea,
    0x3fc61c1ab9d55d30,
    0x3fc69e1552567517,
    0x3fc720278094cd3c,
    0x3fc7a251d80666ab,
    0x3fc82494ed0e78fc,
    0x3fc8a6f1550413c4,
    0x3fc92967a638db38,
    0x3fc9abf877ffe0e8,
    0x3fca2ea462b4998e,
    0x3fcab16bffc1f0dd,
    0x3fcb344fe9a97c4d,
    0x3fcbb750bc0acdef,
    0x3fcc3a6f13aae84b,
    0x3fccbdab8e7bd466,
    0x3fcd4106cba45b08,
    0x3fcdc4816b87e25e,
    0x3fce481c0fce7134,
    0x3fcecbd75b6cd8f0,
    0x3fcf4fb3f2ad079b,
    0x3fcfd3b27b368330,
    0x3fd02be9ce0b87cd,
    0x3fd06e0bfee5c057,
    0x3fd0b04025245ccc,
    0x3fd0f28696826d95,
    0x3fd134dfa9805147,
    0x3fd1774bb5687cf9,
    0x3fd1b9cb12545e62,
    0x3fd1fc5e19315893,
    0x3fd23f0523c5dc2b,
    0x3fd281c08cb69be8,
    0x3fd2c490af8bde81,
    0x3fd30775e8b6eeb9,
    0x3fd34a709597aab1,
    0x3fd38d8114823369,
    0x3fd3d0a7c4c4bd9c,
    0x3fd413e506ad84ee,
    0x3fd457393b90e2aa,
    0x3fd49aa4c5cf8926,
    0x3fd4de2808dce513,
    0x3fd521c36945a5f2,
    0x3fd565774cb66f02,
    0x3fd5a9441a02b1fd,
    0x3fd5ed2a392bb50f,
    0x3fd6312a1367c57c,
    0x3fd675441329986e,
    0x3fd6b978a427db95,
    0x3fd6fdc83364f719,
    0x3fd742332f3702b4,
    0x3fd786ba074fef93,
    0x3fd7cb5d2cc5e8ed,
    0x3fd8101d121bed2d,
    0x3fd854fa2b4aa1a3,
    0x3fd899f4edc962d3,
    0x3fd8df0dd0979384,
    0x3fd924454c462cc4,
    0x3fd9699bdb019139,
    0x3fd9af11f89ba61c,
    0x3fd9f4a82296347b,
    0x3fda3a5ed82d9537,
    0x3fda80369a63aaa8,
    0x3fdac62fec0b2a92,
    0x3fdb0c4b51d33b86,
    0x3fdb5289525368ab,
    0x3fdb98ea7617ef3a,
    0x3fdbdf6f47ae6904,
    0x3fdc261853b2d785,
    0x3fdc6ce628dd132c,
    0x3fdcb3d9580ea2b8,
    0x3fdcfaf27460fe9f,
    0x3fdd4232133444ad,
    0x3fdd8998cc3e6049,
    0x3fddd127399aabe7,
    0x3fde18ddf7da106b,
    0x3fde60bda613a78f,
    0x3fdea8c6e5f5e67f,
    0x3fdef0fa5bd85625,
    0x3fdf3958aecddef4,
    0x3fdf81e288b7ae20,
    0x3fdfca989658baaf,
    0x3fe009bdc3b4f877,
    0x3fe02e46075785a1,
    0x3fe052e571060fd4,
    0x3fe0779c5d4df4b8,
    0x3fe09c6b2a636bb7,
    0x3fe0c152382d7366,
    0x3fe0e651e85229ce,
    0x3fe10b6a9e43942f,
    0x3fe1309cbf4cdb24,
    0x3fe155e8b2a00052,
    0x3fe17b4ee1641318,
    0x3fe1a0cfb6c3e9eb,
    0x3fe1c66b9ffd666d,
    0x3fe1ec230c714a96,
    0x3fe211f66db3a5a1,
    0x3fe237e6379cdfc6,
    0x3fe25df2e05b6c41,
    0x3fe2841ce0862974,
    0x3fe2aa64b32f7783,
    0x3fe2d0cad5f90e20,
    0x3fe2f74fc9289adc,
    0x3fe31df40fbd31cd,
    0x3fe344b82f859adf,
    0x3fe36b9cb13786e1,
    0x3fe392a22087b7e9,
    0x3fe3b9c90c43296d,
    0x3fe3e11206694523,
    0x3fe4087da4473296,
    0x3fe4300c7e945024,
    0x3fe457bf318fe517,
    0x3fe47f965d201d78,
    0x3fe4a792a4f26152,
    0x3fe4cfb4b09d1a3e,
    0x3fe4f7fd2bc2fb34,
    0x3fe5206cc637e012,
    0x3fe5490434275b92,
    0x3fe571c42e3d0be7,
    0x3fe59aad71ced00f,
    0x3fe5c3c0c108f95c,
    0x3fe5ecfee31c96e7,
    0x3fe61668a46ffa82,
    0x3fe63ffed6d198f6,
    0x3fe669c251ad69e7,
    0x3fe693b3f244ee17,
    0x3fe6bdd49bea05ce,
    0x3fe6e825383cc40b,
    0x3fe712a6b76c6e92,
    0x3fe73d5a107bde74,
    0x3fe76840418978a7,
    0x3fe7935a501afa78,
    0x3fe7bea9496d5a54,
    0x3fe7ea2e42c9027a,
    0x3fe815ea59dab0a2,
    0x3fe841deb5114bb4,
    0x3fe86e0c84010764,
    0x3fe89a74ffcc34a4,
    0x3fe8c7196b9225de,
    0x3fe8f3fb14e496b4,
    0x3fe9211b54441083,
    0x3fe94e7b8da3cf7a,
    0x3fe97c1d30f5b7d2,
    0x3fe9aa01babef75e,
    0x3fe9d82ab4b5fdfd,
    0x3fea0699b66a8718,
    0x3fea355065f87fa4,
    0x3fea645078c6a78c,
    0x3fea939bb451e2a0,
    0x3feac333ef06451a,
    0x3feaf31b1127022e,
    0x3feb235315c680dc,
    0x3feb53de0bcffc24,
    0x3feb84be172438ef,
    0x3febb5f571cb0571,
    0x3febe7866d3b6480,
    0x3fec197373bc7bf1,
    0x3fec4bbf09e19830,
    0x3fec7e6bd023da76,
    0x3fecb17c849c7288,
    0x3fece4f404e29b3a,
    0x3fed18d55010f295,
    0x3fed4d2388f6360b,
    0x3fed81e1f875ea8d,
    0x3fedb714101e0a0e,
    0x3fedecbd6cf77786,
    0x3fee22e1da97bb17,
    0x3fee5985567b665d,
    0x3fee90ac13b18234,
    0x3feec85a7ee191da,
    0x3fef009542b712f2,
    0x3fef39614cbef7d4,
    0x3fef72c3d2c5752a,
    0x3fefacc258c4aaf9,
    0x3fefe762b77744d5,
    0x3ff0115591d29d12,
    0x3ff02f511b223c0f,
    0x3ff04da77ac5c9e5,
    0x3ff06c5c6f8ce9cc,
    0x3ff08b73f9af1058,
    0x3ff0aaf2613700b3,
    0x3ff0cadc3d4378b1,
    0x3ff0eb367c3fd618,
    0x3ff10c066d3e6932,
    0x3ff12d51caa6b58b,
    0x3ff14f1ec67484ed,
    0x3ff1717418520341,
    0x3ff194590de7e7f6,
    0x3ff1b7d59dd40ba2,
    0x3ff1dbf27dd2221a,
    0x3ff200b93cc5a540,
    0x3ff2263461820ad8,
    0x3ff24c6f8f6affb2,
    0x3ff27377b2570a1e,
    0x3ff29b5b338b7c8d,
    0x3ff2c42a3a3c7a87,
    0x3ff2edf6fac7f5b8,
    0x3ff318d619008ed9,
    0x3ff344df237486d7,
    0x3ff3722d2feb24c8,
    0x3ff3a0dfa4bb4aff,
    0x3ff3d11b3fc3b697,
    0x3ff4030b73c55372,
    0x3ff436e4418e69c0,
    0x3ff46ce4c738c4ea,
    0x3ff4a55ae332c7a5,
    0x3ff4e0a887c40a9c,
    0x3ff51f4bd13f8591,
    0x3ff561ebd9c18cd3,
    0x3ff5a96e34bc532b,
    0x3ff5f71d7ff42c8a,
    0x3ff64cf55148366e,
    0x3ff6ae4c63222736,
    0x3ff721a5d8718655,
    0x3ff7b7d33b928c5b,
    0x3ff921fb54442d18,
];
const COS_TAB: [u64; 257] = [
    0x3ff0000000000000,
    0x3fefffeffffbfffe,
    0x3fefffbfffbfff80,
    0x3fefff6ffebbfa4e,
    0x3feffefffbffdfff,
    0x3feffe6ff63b85e7,
    0x3feffdbfebbe9360,
    0x3feffcefda786870,
    0x3feffbffbff7fec0,
    0x3feffaef996bc4e8,
    0x3feff9bf63a1740b,
    0x3feff86f1b05dfb0,
    0x3feff6febba4bfea,
    0x3feff56e412875ab,
    0x3feff3bda6d9c950,
    0x3feff1ece79fa355,
    0x3fefeffbfdfebf1f,
    0x3fefedeae41957e6,
    0x3fefebb993aecf99,
    0x3fefe968061b4fc8,
    0x3fefe6f634576477,
    0x3fefe46416f790d1,
    0x3fefe1b1a62bddad,
    0x3fefdeded9bf61d3,
    0x3fefdbeba917c3f5,
    0x3fefd8d80b34b63e,
    0x3fefd5a3f6af6b74,
    0x3fefd24f61ba0590,
    0x3fefceda421efdb5,
    0x3fefcb448d40857c,
    0x3fefc78e3817e16e,
    0x3fefc3b73734bca2,
    0x3fefbfbf7ebc755f,
    0x3fefbba7026962a7,
    0x3fefb76db58a1299,
    0x3fefb3138b008181,
    0x3fefae987541497f,
    0x3fefa9fc6652caa7,
    0x3fefa53f4fcc4b79,
    0x3fefa06122d5118c,
    0x3fef9b61d0237250,
    0x3fef964147fbdbbf,
    0x3fef90ff7a2fd4d2,
    0x3fef8b9c561cf5a1,
    0x3fef8617caabd6f6,
    0x3fef8071c64ef938,
    0x3fef7aaa3701a270,
    0x3fef74c10a46b354,
    0x3fef6eb62d27730d,
    0x3fef68898c325199,
    0x3fef623b1379a09b,
    0x3fef5bcaae92424e,
    0x3fef553848924e81,
    0x3fef4e83cc0fad49,
    0x3fef47ad231ea746,
    0x3fef40b437506b2f,
    0x3fef3998f1b1886c,
    0x3fef325b3ac85e81,
    0x3fef2afafa9380f9,
    0x3fef237818880fa4,
    0x3fef1bd27b9002c4,
    0x3fef140a0a086af1,
    0x3fef0c1ea9bfa45f,
    0x3fef04103ff37d41,
    0x3feefbdeb14f4eda,
    0x3feef389e1ea090d,
    0x3feeeb11b5442ff1,
    0x3feee2760e45cb23,
    0x3feed9b6cf3c4663,
    0x3feed0d3d9d8432f,
    0x3feec7cd0f2b5adf,
    0x3feebea24fa5d0ec,
    0x3feeb5537b1434da,
    0x3feeabe0709cf371,
    0x3feea2490ebdd6b8,
    0x3fee988d33497437,
    0x3fee8eacbb648910,
    0x3fee84a78383435d,
    0x3fee7a7d6766784b,
    0x3fee702e4218c668,
    0x3fee65b9edeba38e,
    0x3fee5b20447455cb,
    0x3fee50611e88d6b5,
    0x3fee457c543ca073,
    0x3fee3a71bcdd63de,
    0x3fee2f412eefa6f9,
    0x3fee23ea802b4b1a,
    0x3fee186d8577f9ec,
    0x3fee0cca12e97895,
    0x3fee00fffbbbe023,
    0x3fedf50f124fba75,
    0x3fede8f7282602ae,
    0x3feddcb80ddc085b,
    0x3fedd05193273445,
    0x3fedc3c386d0ae09,
    0x3fedb70db6b0e156,
    0x3fedaa2fefaae1d8,
    0x3fed9d29fda7ac9c,
    0x3fed8ffbab9145d5,
    0x3fed82a4c34db1c6,
    0x3fed75250db9c792,
    0x3fed677c52a3dc9b,
    0x3fed59aa58c6471c,
    0x3fed4baee5c1b694,
    0x3fed3d89be176072,
    0x3fed2f3aa522ff95,
    0x3fed20c15d14a4e5,
    0x3fed121da6ea5769,
    0x3fed034f42698214,
    0x3fecf455ee182d6d,
    0x3fece5316736032e,
    0x3fecd5e169b519d7,
    0x3fecc665b0328622,
    0x3fecb6bdf3eeb01f,
    0x3feca6e9ecc569b9,
    0x3fec96e95125c43e,
    0x3fec86bbd609a260,
    0x3fec76612eed0424,
    0x3fec65d90dc509f4,
    0x3fec552322f6abf5,
    0x3fec443f1d4d22af,
    0x3fec332ca9effdd0,
    0x3fec21eb7458e5cc,
    0x3fec107b264904d9,
    0x3febfedb67be13b3,
    0x3febed0bdee7064d,
    0x3febdb0c30185485,
    0x3febc8dbfdbfda88,
    0x3febb67ae8584caa,
    0x3feba3e88e5c39ec,
    0x3feb91248c38986b,
    0x3feb7e2e7c3ed68e,
    0x3feb6b05f6966b9b,
    0x3feb57aa912de205,
    0x3feb441bdfab5580,
    0x3feb3059735c5e90,
    0x3feb1c62db2564ff,
    0x3feb0837a370523a,
    0x3feaf3d7561a9c44,
    0x3feadf417a62a16d,
    0x3feaca7594d44cbd,
    0x3feab5732734fa47,
    0x3feaa039b06e926d,
    0x3fea8ac8ac79d249,
    0x3fea751f9447b724,
    0x3fea5f3dddaa0225,
    0x3fea4922fb3ac8c2,
    0x3fea32ce5c4305ef,
    0x3fea1c3f6ca01f29,
    0x3fea057594a84fc8,
    0x3fe9ee70390dec3c,
    0x3fe9d72ebac16dd6,
    0x3fe9bfb076d236eb,
    0x3fe9a7f4c64dfe15,
    0x3fe98ffafe1ece30,
    0x3fe977c26ee7878a,
    0x3fe95f4a64decda8,
    0x3fe9469227a84b4c,
    0x3fe92d98fa2c355d,
    0x3fe9145e1a6cf381,
    0x3fe8fae0c15ad38a,
    0x3fe8e12022a5ab3a,
    0x3fe8c71b6c8c49b4,
    0x3fe8acd1c7a997f1,
    0x3fe8924256bf4545,
    0x3fe8776c367dda86,
    0x3fe85c4e7d4a0bb1,
    0x3fe840e83aff1d1d,
    0x3fe8253878ae2e09,
    0x3fe8093e385a3700,
    0x3fe7ecf874b086df,
    0x3fe7d06620bd8524,
    0x3fe7b386279d7bf3,
    0x3fe796576c292765,
    0x3fe778d8c89dc27c,
    0x3fe75b090e40447a,
    0x3fe73ce704fb7b23,
    0x3fe71e716af8a794,
    0x3fe6ffa6f4323c0d,
    0x3fe6e0864a0050d6,
    0x3fe6c10e0a9e5d66,
    0x3fe6a13cc8a9b946,
    0x3fe681110a985d4d,
    0x3fe660894a2751cc,
    0x3fe63fa3f3c02962,
    0x3fe61e5f65d4d978,
    0x3fe5fcb9f031317b,
    0x3fe5dab1d341202a,
    0x3fe5b8453f4ae294,
    0x3fe59572539c229b,
    0x3fe572371da8f26e,
    0x3fe54e91981b7778,
    0x3fe52a7fa9d2f8ea,
    0x3fe505ff24d0e46b,
    0x3fe4e10dc51235a7,
    0x3fe4bba92f53830a,
    0x3fe495ceefbdc28b,
    0x3fe46f7c7879a3bc,
    0x3fe448af2027201c,
    0x3fe4216420369e50,
    0x3fe3f9989320b7f7,
    0x3fe3d14972795a11,
    0x3fe3a87394da947a,
    0x3fe37f13aba2fbb6,
    0x3fe355264082fea0,
    0x3fe32aa7b2d3fd8f,
    0x3fe2ff9434b34639,
    0x3fe2d3e7c7da540a,
    0x3fe2a79e3a2cd2e6,
    0x3fe27ab321f3dcf1,
    0x3fe24d21d9bcbd2d,
    0x3fe21ee57bd01fd8,
    0x3fe1eff8dd34fde3,
    0x3fe1c0568830ae9d,
    0x3fe18ff8b63353dc,
    0x3fe15ed9491d3888,
    0x3fe12cf1c3c6a214,
    0x3fe0fa3b41afe8ac,
    0x3fe0c6ae6dbb479d,
    0x3fe0924377cc95c0,
    0x3fe05cf20924c255,
    0x3fe026b137474aca,
    0x3fdfdeeeea5d2083,
    0x3fdf6e75051127be,
    0x3fdefbdeb14f4ed9,
    0x3fde87142982b1b2,
    0x3fde0ffbbe00c34f,
    0x3fdd96799ba6f66c,
    0x3fdd1a6f89821640,
    0x3fdc9bbc9bb903fc,
    0x3fdc1a3cd9862dfc,
    0x3fdb95c8d37c8daa,
    0x3fdb0e35269b38f4,
    0x3fda8351e7be222b,
    0x3fd9f4e9f1b5859e,
    0x3fd962c20e982fea,
    0x3fd8cc97f2912db7,
    0x3fd83220fb33564e,
    0x3fd79308a1dd964b,
    0x3fd6eeee8953be07,
    0x3fd645640568c1c3,
    0x3fd595e8ede2700c,
    0x3fd4dfe7790ba697,
    0x3fd422aeba618155,
    0x3fd35d6b2ed1914a,
    0x3fd28f1c6c540fb9,
    0x3fd1b6867c415165,
    0x3fd0d21c6aeb714f,
    0x3fcfbfbf7ebc755d,
    0x3fcdba59d10bfe0a,
    0x3fcb8cc9d3952a43,
    0x3fc92ca4f010700e,
    0x3fc689f26c6b01d5,
    0x3fc389d6226c1299,
    0x3fbfeffbfdfebf21,
    0x3fb69af589b35960,
    0x3c91a62633145c07,
];

#[cfg(test)]
mod tests {
    use super::atan2;

    /// Values from the game's own `Mth.atan2`.
    #[test]
    fn the_arctangent_is_the_game_one() {
        let cases = [
            (1.0, 1.0, 0.7853981366411398),
            (-0.3, 0.7, -0.4048926939244048),
            (0.2, -0.9, 2.922923696195884),
            (-5.0, -1.0, -1.7681905726152016),
            (0.0, 1.0, 0.0),
            (1.0, 0.0, std::f64::consts::FRAC_PI_2),
            (-0.1, 1.0e-9, -1.5707963168123917),
            (0.0, -0.1, std::f64::consts::PI),
        ];
        for (y, x, want) in cases {
            assert_eq!(atan2(y, x), want, "atan2({y}, {x})");
        }
    }
}

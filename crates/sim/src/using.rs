//! A player's right-click on blocks the simulator has no kind for, once `useItemOn` (in
//! [`held`](crate::held)) passes it on: each class's `useWithoutItem`, as
//! `ServerPlayerGameMode.useItemOn` runs it. A block's menu opens for a player entity
//! (see [`menu`](crate::menu)); a screen the simulator has no menu for is noted.

use crate::Sim;
use crate::actor::UseResult;
use crate::blocks::P;
use crate::entity::EntityKind;
use crate::level::flag;
use crate::vibration::{Context, GameEvent, Source};
use crate::world::Stack;
use rdk_core::Pos;
use rdk_core::nbt::Nbt;
use rdk_core::{Dir, data::StateId};

/// What the simulator assumes of the player who clicks. The defaults are the bench player's: a
/// survival player with a full stomach who is no operator.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Player {
    /// `Player.canEat(false)`: whether it is hungry enough to eat cake.
    pub hungry: bool,
    /// `Player.canUseGameMasterBlocks`: an operator in creative mode.
    pub game_master: bool,
    /// A creative player: `preventsBlockDrops` and `instabuild`.
    pub creative: bool,
    /// Its `WardenSpawnTracker`.
    pub warden_tracker: crate::sculk::WardenSpawnTracker,
}

/// Classes whose `useWithoutItem` only opens a screen.
const SCREENS: &[&str] = &[
    "AbstractFurnaceBlock",
    "AnvilBlock",
    "BeaconBlock",
    "BrewingStandBlock",
    "CartographyTableBlock",
    "CrafterBlock",
    "CraftingTableBlock",
    "DispenserBlock",
    "EnchantingTableBlock",
    "GrindstoneBlock",
    "HopperBlock",
    "LoomBlock",
    "SmithingTableBlock",
    "StonecutterBlock",
];

impl Sim {
    /// The player the simulator assumes clicks, to change what it assumes.
    pub fn player_mut(&mut self) -> &mut Player {
        &mut self.player
    }

    /// `AbstractBedBlock.useWithoutItem`: the bench cannot sleep, but can wake a villager
    /// and blow a bed up.
    fn bench_use_bed(&mut self, pos: Pos, s: StateId) -> UseResult {
        let Some(facing) = self.p.data.get(s, "facing").and_then(Dir::parse) else { return UseResult::Success };
        let (other, part, head) = match self.p.data.get(s, "part") {
            Some("head") => (pos.offset(facing.opposite()), "foot", pos),
            Some("foot") => {
                let head = pos.offset(facing);
                (head, "head", head)
            }
            _ => return UseResult::Success,
        };
        let counterpart = self.get(other);
        if self.block(counterpart) != self.block(s)
            || self.p.data.get(counterpart, "part") != Some(part)
        {
            return UseResult::Success;
        }
        if self.destroy_bed_on_use(head) || self.p.data.get(self.get(head), "occupied") != Some("true") {
            return UseResult::Success;
        }
        let (x, y, z) = (f64::from(head.x), f64::from(head.y), f64::from(head.z));
        let sleepers = self.entities_in(
            &[x, y, z, x + 1.0, y + 1.0, z + 1.0],
            |e| matches!(&e.kind, EntityKind::Living(l) if l.id == "minecraft:villager" && l.sleeping.is_some()),
        );
        if let Some(i) = sleepers.into_iter().next() {
            self.stop_sleeping(i);
        }
        UseResult::Success
    }

    /// `useWithoutItem`, by the class whose version the block runs.
    pub(crate) fn use_without_item(&mut self, pos: Pos, s: StateId, face: Dir, hit: [f64; 3], facing: Dir) -> UseResult {
        let info = self.p.info(s);
        let Some(class) = info.declarer("useWithoutItem") else { return UseResult::Pass };
        let class = class.to_string();
        match class.as_str() {
            "BellBlock" => self.bell_hit(pos, s, face, hit[1] - pos.y as f64, Some(self.actor_source())).into(),
            "CakeBlock" => self.eat_cake(pos, s).into(),
            "CandleCakeBlock" => {
                let Some(cake) = self.p.data.block_index("minecraft:cake").map(|b| self.p.default_of(b)) else {
                    return UseResult::Pass;
                };
                let eaten = self.eat_cake(pos, cake);
                if eaten {
                    // `dropResources`: the candle drops.
                    self.drop_at(pos, s);
                }
                eaten.into()
            }
            "CaveVinesBlock" | "CaveVinesPlantBlock" => {
                // `CaveVines.use`.
                if self.p.data.get(s, "berries") != Some("true") {
                    return UseResult::Pass;
                }
                // The `harvest/cave_vine` loot table gives one berry and draws nothing.
                self.pop_resource(pos, "minecraft:glow_berries", 1);
                // The sound's pitch: `Mth.randomBetween(random, 0.8F, 1.2F)`.
                self.random.next_float();
                let picked = self.p.data.with(s, "berries", "false");
                self.set_block(pos, picked, flag::CLIENTS);
                self.player_event(GameEvent::BlockChange, pos, Some(picked));
                UseResult::Success
            }
            "ChiseledBookShelfBlock" => self.take_book(pos, s, face, hit),
            "ComposterBlock" => {
                if self.p.index(s, P::Level) != 8 {
                    return UseResult::Pass;
                }
                // `ComposterBlock.extractProduce`.
                let at = self.offset_random_xz(pos);
                self.spawn_stack(at, "minecraft:bone_meal", 1);
                self.chance(pos, "the bone meal pops out at a place drawn by chance");
                let emptied = self.p.with_index(s, P::Level, 0);
                self.set_block(pos, emptied, flag::ALL);
                self.player_event(GameEvent::BlockChange, pos, Some(emptied));
                UseResult::Success
            }
            // `DecoratedPotBlock.useWithoutItem`: `wobble(NEGATIVE)` sends block event 1 with
            // the style's ordinal; the wobble only shows.
            "DecoratedPotBlock" => {
                let has = self.bes.get(pos).is_some();
                if has {
                    self.block_event(pos, self.block(s), 1, 1);
                    self.player_event(GameEvent::BlockChange, pos, None);
                }
                has.into()
            }
            "DragonEggBlock" => {
                self.dragon_egg_teleport(s, pos);
                UseResult::Success
            }
            "FlowerPotBlock" => {
                if self.p.info(s).id == "minecraft:flower_pot" {
                    return UseResult::Consume;
                }
                if let Some(plant) = self.p.info(s).fields.get("potted").and_then(|v| v.as_str()) {
                    let item = self.p.data.block_index(plant).map(|b| self.p.info(self.p.default_of(b)).item.clone());
                    if let Some(item) = item.filter(|i| !i.is_empty()) {
                        let plant = self.stack_of(&item);
                        self.actor_give(plant);
                    }
                }
                if let Some(pot) = self.p.data.block_index("minecraft:flower_pot") {
                    self.set_block(pos, self.p.default_of(pot), flag::ALL);
                    self.player_event(GameEvent::BlockChange, pos, None);
                }
                UseResult::Success
            }
            "JukeboxBlock" => self.eject_record(pos, s).into(),
            "LightBlock" => {
                if !self.actor_game_master() {
                    return UseResult::Consume;
                }
                self.set_block(pos, self.p.cycle(s, P::Level), flag::CLIENTS);
                UseResult::Success
            }
            "MovingPistonBlock" => {
                if self.bes.get(pos).is_some() {
                    return UseResult::Pass;
                }
                self.remove_block(pos, false);
                UseResult::Consume
            }
            "RespawnAnchorBlock" => {
                if self.p.data.get(s, "charges") == Some("0") {
                    return UseResult::Pass;
                }
                if !self.dimension_type().respawn_anchor_works {
                    self.respawn_anchor_explode(pos);
                    return UseResult::Success;
                }
                let Some(i) = self.actor() else { return UseResult::Success };
                let dimension = self.dimension();
                let spawn = crate::mob::player_sleep::Respawn { dimension, pos, y_rot: 0.0, x_rot: 0.0, forced: false };
                match self.living_mut(i).player.as_mut() {
                    Some(p) if p.respawn.is_none_or(|r| (r.dimension, r.pos) != (spawn.dimension, pos)) => {
                        p.respawn = Some(spawn);
                        UseResult::Success
                    }
                    _ => UseResult::Consume,
                }
            }
            "SweetBerryBushBlock" => {
                let age: i32 = self.p.data.get(s, "age").and_then(|a| a.parse().ok()).unwrap_or(0);
                if age <= 1 {
                    return UseResult::Pass;
                }
                // The `harvest/sweet_berry_bush` loot table: one berry when fully grown, then
                // `between(1, 2)` more from the table's own generator. Every pool is drawn before
                // any item pops out.
                let more = self.loot_random("minecraft:harvest/sweet_berry_bush").next_int_between(1, 2);
                self.chance(pos, "how many berries a bush gives is drawn by chance");
                if age == 3 {
                    self.pop_resource(pos, "minecraft:sweet_berries", 1);
                }
                self.pop_resource(pos, "minecraft:sweet_berries", more as u32);
                // The sound's pitch: `0.8F + random.nextFloat() * 0.4F`.
                self.random.next_float();
                let picked = self.p.data.with(s, "age", "1");
                self.set_block(pos, picked, flag::CLIENTS);
                self.player_event(GameEvent::BlockChange, pos, Some(picked));
                UseResult::Success
            }
            // `FenceBlock.useWithoutItem`.
            "FenceBlock" if self.actor().is_some_and(|p| self.bind_player_mobs(p, pos)) => UseResult::Success,
            "FenceBlock" => UseResult::Pass,
            "AbstractBedBlock" => match self.actor() {
                Some(i) => self.player_use_bed(i, pos, s),
                None => self.bench_use_bed(pos, s),
            },
            // `LecternBlock.useWithoutItem`: a book opens its screen; without one the click is used.
            "LecternBlock" => {
                if self.p.flag(s, P::HasBook) {
                    self.open_screen(pos);
                    return UseResult::Success;
                }
                UseResult::Consume
            }
            "SignBlock" => self.sign_use_without_item(pos, s, hit, facing).into(),
            // `RdkPlayer.openMenu` opens nothing. A player entity uses `player_open_container`.
            "ChestBlock" | "BarrelBlock" | "EnderChestBlock" | "ShulkerBoxBlock" => {
                if let Some(a) = self.acting {
                    self.player_open_container(a.uid, pos);
                    return UseResult::Success;
                }
                if self.container_menu_at(pos).is_some() {
                    self.note_piglins_would_anger(pos);
                }
                UseResult::Success
            }
            // Game master blocks open their screens only for an operator. What the structure block's
            // does is `set_structure_block`.
            "CommandBlock" | "JigsawBlock" | "StructureBlock" | "TestBlock" | "TestInstanceBlock" => {
                if self.bes.get(pos).is_none() {
                    return UseResult::Pass;
                }
                if self.actor_game_master() {
                    self.note(pos, "opens a screen, which is not simulated");
                }
                self.actor_game_master().into()
            }
            c if SCREENS.contains(&c) => {
                self.open_screen(pos);
                UseResult::Success
            }
            _ => UseResult::Pass,
        }
    }

    /// Opens the block's menu for a player entity, if the simulator has it.
    fn open_screen(&mut self, pos: Pos) {
        match self.acting {
            Some(a) if self.container_menu_at(pos).is_some() => {
                self.player_open_container(a.uid, pos);
            }
            _ => self.note(pos, "opens a screen, which is not simulated"),
        }
    }

    /// `AbstractCandleBlock.extinguish`: `setLit(false)` with neighbour updates.
    pub(crate) fn extinguish(&mut self, pos: Pos, s: StateId) {
        self.set_block(pos, self.p.data.with(s, "lit", "false"), flag::ALL | flag::IMMEDIATE);
    }

    /// `CakeBlock.eat`: a bite, or the last bite takes the cake away.
    fn eat_cake(&mut self, pos: Pos, s: StateId) -> bool {
        if !self.actor_hungry() {
            return false;
        }
        if let Some(i) = self.actor() {
            self.player_eat(i, 2, 0.1);
        }
        self.player_event(GameEvent::Eat, pos, None);
        let bites: i32 = self.p.data.get(s, "bites").and_then(|b| b.parse().ok()).unwrap_or(0);
        if bites < 6 {
            self.set_block(pos, self.p.data.with(s, "bites", &(bites + 1).to_string()), flag::ALL);
        } else {
            self.remove_block(pos, false);
            self.player_event(GameEvent::BlockDestroy, pos, None);
        }
        true
    }

    /// `BellBlock.onHit` by the player `by`, or by none: only the bell's sides ring it.
    pub(crate) fn bell_hit(&mut self, pos: Pos, s: StateId, face: Dir, click_y: f64, by: Option<Source>) -> bool {
        // `isProperHit`.
        let facing = self.p.dir(s, P::Facing);
        let proper = face.is_horizontal()
            && click_y <= 0.8124f32 as f64
            && match self.p.data.get(s, "attachment") {
                Some("floor") => facing.axis() == face.axis(),
                Some("single_wall" | "double_wall") => facing.axis() != face.axis(),
                Some("ceiling") => true,
                _ => false,
            };
        if !proper {
            return false;
        }
        let rings = self.bes.get(pos).is_some();
        self.ring_bell(pos, Some(face), by);
        if let (true, Some(Source::Entity(uid))) = (rings, by)
            && let Some(i) = self.index_of(uid)
        {
            self.award_custom(i, "bell_ring", 1);
        }
        true
    }

    /// `BellBlock.attemptToRing`: `BellBlockEntity.onHit` sends block event 1 with the side hit,
    /// or with the bell's facing when nothing hit a side, and the ringing is a vibration.
    pub(crate) fn ring_bell(&mut self, pos: Pos, side: Option<Dir>, by: Option<Source>) {
        if self.bes.get(pos).is_none() {
            return;
        }
        let s = self.get(pos);
        let side = side.unwrap_or_else(|| self.p.dir(s, P::Facing));
        self.bell_struck(pos);
        self.block_event(pos, self.block(s), 1, side as i32);
        self.game_event_at(GameEvent::BlockChange, pos, Context::of(by, None));
    }

    /// `ChiseledBookShelfBlock.useWithoutItem`: takes the book from the slot clicked.
    fn take_book(&mut self, pos: Pos, s: StateId, face: Dir, hit: [f64; 3]) -> UseResult {
        if self.bes.get(pos).is_none() {
            return UseResult::Pass;
        }
        let facing = self.p.dir(s, P::Facing);
        // `SelectableSlotContainer.getHitSlot`: two rows of three on the front face.
        if face != facing {
            return UseResult::Pass;
        }
        let at = pos.offset(face);
        let (rx, ry, rz) = (hit[0] - at.x as f64, hit[1] - at.y as f64, hit[2] - at.z as f64);
        let (x, y) = match face {
            Dir::North => ((1.0 - rx) as f32, ry as f32),
            Dir::South => (rx as f32, ry as f32),
            Dir::West => (rz as f32, ry as f32),
            Dir::East => ((1.0 - rz) as f32, ry as f32),
            _ => return UseResult::Pass,
        };
        let section = |c: f32, n: i32| ((c * 16.0 / (16.0 / n as f32)).floor() as i32).clamp(0, n - 1);
        let slot = section(x, 3) + section(1.0 - y, 2) * 3;
        let key = format!("slot_{slot}_occupied");
        if self.p.data.get(s, &key) != Some("true") {
            return UseResult::Consume;
        }
        // `removeBook`: the block entity's `removeItem`, then `updateState`.
        let taken = self.slot_item(pos, slot).and_then(|t| self.stack_from_nbt(&t));
        let mut removed = false;
        if let Some(be) = self.bes.get_mut(pos) {
            let mut tag = match be.nbt.take() {
                Some(Nbt::Compound(m)) => m,
                _ => Default::default(),
            };
            if let Some(Nbt::List(items)) = tag.get_mut("Items") {
                let before = items.len();
                items.retain(|it| !matches!(it, Nbt::Compound(m) if slot_of(m.get("Slot")) == Some(slot)));
                removed = items.len() != before;
            }
            if removed {
                tag.insert("last_interacted_slot".into(), Nbt::Int(slot));
            }
            be.nbt = Some(Nbt::Compound(tag));
        }
        if removed {
            let occupied = |sim: &Sim, i: i32| {
                let tag = sim.bes.get(pos).and_then(|b| b.nbt.as_ref());
                matches!(tag, Some(Nbt::Compound(m)) if matches!(m.get("Items"), Some(Nbt::List(l))
                    if l.iter().any(|it| matches!(it, Nbt::Compound(c) if slot_of(c.get("Slot")) == Some(i)))))
            };
            let mut n = s;
            for i in 0..6 {
                n = self.p.data.with(
                    n,
                    &format!("slot_{i}_occupied"),
                    if occupied(self, i) { "true" } else { "false" },
                );
            }
            self.set_block(pos, n, flag::ALL);
            self.game_event_at(GameEvent::BlockChange, pos, Context::state(n));
            if let Some(book) = taken {
                self.actor_give(book);
            }
            self.player_event(GameEvent::BlockChange, pos, None);
        }
        UseResult::Success
    }

    /// `JukeboxBlock.useWithoutItem`: `JukeboxBlockEntity.popOutTheItem` throws the record out.
    fn eject_record(&mut self, pos: Pos, s: StateId) -> bool {
        if self.p.data.get(s, "has_record") != Some("true") || self.bes.get(pos).is_none() {
            return false;
        }
        let Some(record) = self.be_tag(pos, "RecordItem").and_then(|r| self.stack_from_nbt(&r)) else { return true };
        let block = self.block(s);
        self.jukebox_set_item(pos, None);
        let at = self.offset_random_xz(pos);
        let i = self.spawn_stack(at, &record.item, record.count);
        if let EntityKind::Item { stack, .. } = &mut self.entities[i].kind {
            *stack = record;
        }
        self.chance(pos, "the record pops out at a place drawn by chance");
        // `onSongChanged`.
        self.update_neighbors_at(pos, block);
        self.block_entity_changed(pos);
        true
    }

    /// `Block.popResource`: the item appears within a quarter block of the middle, each axis drawn
    /// by `Mth.nextDouble(random, -0.25, 0.25)`; it starts half its height (0.25) lower.
    pub(crate) fn pop_resource(&mut self, pos: Pos, item: &str, count: u32) {
        let max = self.p.data.item(item).map_or(64, |i| i.max_stack);
        self.pop_stack(pos, Stack { item: item.to_string(), count, max, components: None });
    }

    /// `Vec3.atLowerCornerWithOffset(pos, 0.5, 1.01, 0.5).offsetRandomXZ(random, 0.7F)`.
    fn offset_random_xz(&mut self, pos: Pos) -> [f64; 3] {
        let x = (self.random.next_float() - 0.5) * 0.7f32;
        let z = (self.random.next_float() - 0.5) * 0.7f32;
        [pos.x as f64 + 0.5 + x as f64, pos.y as f64 + 1.01, pos.z as f64 + 0.5 + z as f64]
    }

    /// `new ItemEntity(level, x, y, z, stack)` with `setDefaultPickUpDelay`.
    fn spawn_stack(&mut self, at: [f64; 3], item: &str, count: u32) -> usize {
        let max = self.p.data.item(item).map_or(64, |i| i.max_stack);
        let stack = Stack { item: item.to_string(), count, max, components: None };
        self.spawn_item(at, stack, 10)
    }

    /// `DragonEggBlock.teleport`: up to 1000 tries at a place near by, which must be air over
    /// something and inside the build height.
    pub(crate) fn dragon_egg_teleport(&mut self, s: StateId, pos: Pos) {
        for _ in 0..1000 {
            let mut d = |n| self.random.next_int(n) - self.random.next_int(n);
            let (dx, dy, dz) = (d(16), d(8), d(16));
            let to = Pos::new(pos.x + dx, pos.y + dy, pos.z + dz);
            if self.is_air(self.get(to))
                && !self.is_air(self.get(to.below()))
                && self.border.contains_block(to)
                && (self.min_y()..=self.max_y()).contains(&to.y)
            {
                self.chance(to, "the dragon egg teleported to a place drawn by chance");
                self.set_block(to, s, flag::CLIENTS);
                self.remove_block(pos, false);
                return;
            }
        }
    }
}

fn slot_of(v: Option<&Nbt>) -> Option<i32> {
    match v {
        Some(Nbt::Byte(n)) => Some(*n as i32),
        Some(Nbt::Int(n)) => Some(*n),
        _ => None,
    }
}

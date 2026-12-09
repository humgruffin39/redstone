//! A player's right-click with an empty hand on blocks the simulator has no kind for: the
//! empty-hand part of each class's `useItemOn`, then its `useWithoutItem`, as
//! `ServerPlayerGameMode.useItemOn` runs them. What only opens a screen, or needs the player's
//! inventory, sleep or advancements, is noted and not simulated.

use crate::Sim;
use crate::blocks::P;
use crate::entity::EntityKind;
use crate::level::flag;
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
}

/// What a `useItemOn` with an empty hand gives back.
enum ItemUse {
    /// The click is used up: true when it counts as success (`consumesAction`).
    Done(bool),
    /// `TRY_WITH_EMPTY_HAND`: go on to `useWithoutItem`.
    TryEmptyHand,
}

/// Classes whose `useWithoutItem` only opens a screen.
const SCREENS: &[&str] = &[
    "AbstractFurnaceBlock",
    "AnvilBlock",
    "BarrelBlock",
    "BeaconBlock",
    "BrewingStandBlock",
    "CartographyTableBlock",
    "ChestBlock",
    "CrafterBlock",
    "CraftingTableBlock",
    "DispenserBlock",
    "EnchantingTableBlock",
    "EnderChestBlock",
    "GrindstoneBlock",
    "HopperBlock",
    "LoomBlock",
    "ShulkerBoxBlock",
    "SmithingTableBlock",
    "StonecutterBlock",
];

impl Sim {
    /// The player the simulator assumes clicks, to change what it assumes.
    pub fn player_mut(&mut self) -> &mut Player {
        &mut self.player
    }

    /// `useItemOn` with an empty hand, then `useWithoutItem`, for a block with no kind of its own.
    /// `face` and `hit` are the face and point clicked. Returns whether the click was used.
    pub(crate) fn class_use(&mut self, pos: Pos, s: StateId, face: Dir, hit: [f64; 3]) -> bool {
        match self.empty_hand_item_use(pos, s, hit) {
            ItemUse::Done(used) => used,
            ItemUse::TryEmptyHand => self.use_without_item(pos, s, face, hit),
        }
    }

    /// The empty-hand part of `useItemOn`.
    fn empty_hand_item_use(&mut self, pos: Pos, s: StateId, hit: [f64; 3]) -> ItemUse {
        let info = self.p.info(s);
        let lit = || self.p.data.get(s, "lit") == Some("true");
        match info.declarer("useItemOn") {
            // `CandleBlock.useItemOn`: an empty hand puts lit candles out (a survival player may build).
            Some("CandleBlock") if lit() => {
                self.extinguish(pos, s);
                ItemUse::Done(true)
            }
            // `CandleCakeBlock.useItemOn`: an empty hand on the upper half puts the candle out.
            Some("CandleCakeBlock") if hit[1] - pos.y as f64 > 0.5 && lit() => {
                self.extinguish(pos, s);
                ItemUse::Done(true)
            }
            // `RedStoneOreBlock.useItemOn`: `interact` lights it; an empty hand is no block item.
            Some("RedStoneOreBlock") => {
                if !lit() {
                    self.set_block(pos, self.p.data.with(s, "lit", "true"), flag::ALL);
                }
                self.note(pos, "lit redstone ore goes out on a random tick, which the simulator does not run");
                ItemUse::Done(true)
            }
            // `CopperGolemStatueBlock.useItemOn` and `WeatheringCopperGolemStatueBlock.useItemOn`:
            // anything but an axe or honeycomb turns the statue to its next pose.
            Some("CopperGolemStatueBlock" | "WeatheringCopperGolemStatueBlock") => {
                let poses = ["standing", "sitting", "running", "star"];
                let now = self.p.data.get(s, "copper_golem_pose").unwrap_or("standing");
                let i = poses.iter().position(|p| *p == now).unwrap_or(0);
                let next = self.p.data.with(s, "copper_golem_pose", poses[(i + 1) % poses.len()]);
                self.set_block(pos, next, flag::ALL);
                ItemUse::Done(true)
            }
            // `LecternBlock.useItemOn`: without a book, an empty main hand passes.
            Some("LecternBlock") if !self.p.flag(s, P::HasBook) => ItemUse::Done(false),
            // `ShelfBlock.useItemOn` swaps with the player's inventory.
            Some("ShelfBlock") => {
                self.note(pos, "taking from or swapping with a shelf needs the player's inventory, which is not simulated");
                ItemUse::Done(false)
            }
            _ => ItemUse::TryEmptyHand,
        }
    }

    /// `useWithoutItem`, by the class whose version the block runs.
    fn use_without_item(&mut self, pos: Pos, s: StateId, face: Dir, hit: [f64; 3]) -> bool {
        let info = self.p.info(s);
        let Some(class) = info.declarer("useWithoutItem") else { return false };
        let class = class.to_string();
        match class.as_str() {
            "BellBlock" => self.bell_hit(pos, s, face, hit[1] - pos.y as f64),
            "CakeBlock" => self.eat_cake(pos, s),
            "CandleCakeBlock" => {
                let Some(cake) = self.p.data.block_index("minecraft:cake").map(|b| self.p.default_of(b)) else {
                    return false;
                };
                let eaten = self.eat_cake(pos, cake);
                if eaten {
                    // `dropResources`: the candle drops.
                    self.drop_at(pos, s);
                }
                eaten
            }
            "CaveVinesBlock" | "CaveVinesPlantBlock" => {
                // `CaveVines.use`.
                if self.p.data.get(s, "berries") != Some("true") {
                    return false;
                }
                self.pop_resource(pos, "minecraft:glow_berries", 1);
                self.set_block(pos, self.p.data.with(s, "berries", "false"), flag::CLIENTS);
                true
            }
            "ChiseledBookShelfBlock" => self.take_book(pos, s, face, hit),
            "ComposterBlock" => {
                if self.p.index(s, P::Level) != 8 {
                    return false;
                }
                // `ComposterBlock.extractProduce`.
                // RANDOM: `offsetRandomXZ(random, 0.7F)` moves the bone meal by
                // `(random.nextFloat() - 0.5F) * 0.7F` on x and z; the smallest is -0.35.
                let at = [pos.x as f64 + 0.5 - 0.35, pos.y as f64 + 1.01, pos.z as f64 + 0.5 - 0.35];
                self.spawn_least_random(at, "minecraft:bone_meal", 1);
                self.note(pos, "where the bone meal pops out is drawn from the game's randomness; the simulator takes the least");
                self.set_block(pos, self.p.with_index(s, P::Level, 0), flag::ALL);
                true
            }
            // `DecoratedPotBlock.useWithoutItem`: it wobbles, which only shows.
            "DecoratedPotBlock" => self.bes.get(pos).is_some(),
            "DragonEggBlock" => {
                // RANDOM: `teleport` tries 1000 places
                // `pos.offset(random.nextInt(16) - random.nextInt(16), random.nextInt(8) - random.nextInt(8),
                // random.nextInt(16) - random.nextInt(16))`; with the smallest draws every try is
                // the egg's own place, which is not air, so it stays.
                self.note(pos, "where a dragon egg teleports is drawn from the game's randomness; the simulator leaves it");
                true
            }
            "FlowerPotBlock" => {
                if self.p.info(s).id == "minecraft:flower_pot" {
                    return true;
                }
                // The plant goes to the player's inventory, which is not simulated.
                self.note(pos, "the plant taken from a pot goes to the player, which is not simulated");
                if let Some(pot) = self.p.data.block_index("minecraft:flower_pot") {
                    self.set_block(pos, self.p.default_of(pot), flag::ALL);
                }
                true
            }
            "JukeboxBlock" => self.eject_record(pos, s),
            "LightBlock" => {
                if !self.player.game_master {
                    return true;
                }
                self.set_block(pos, self.p.cycle(s, P::Level), flag::CLIENTS);
                true
            }
            "MovingPistonBlock" => {
                if self.bes.get(pos).is_some() {
                    return false;
                }
                self.remove_block(pos, false);
                true
            }
            "RespawnAnchorBlock" => {
                if self.p.data.get(s, "charges") == Some("0") {
                    return false;
                }
                // `canSetSpawn` holds only where respawn anchors work, the Nether; the simulator
                // takes the overworld, where `explode` removes the anchor and blows up.
                self.remove_block(pos, false);
                self.note(pos, "a charged respawn anchor explodes outside the Nether; explosions are not simulated");
                true
            }
            "SweetBerryBushBlock" => {
                let age: i32 = self.p.data.get(s, "age").and_then(|a| a.parse().ok()).unwrap_or(0);
                if age <= 1 {
                    return false;
                }
                // The `harvest_sweet_berry_bush` loot table: one berry when fully grown, and
                // RANDOM: `between(1, 2)` more; the smallest is 1.
                if age == 3 {
                    self.pop_resource(pos, "minecraft:sweet_berries", 1);
                }
                self.pop_resource(pos, "minecraft:sweet_berries", 1);
                self.note(pos, "how many berries a bush gives is drawn from the game's randomness; the simulator takes the least");
                self.set_block(pos, self.p.data.with(s, "age", "1"), flag::CLIENTS);
                true
            }
            // `FenceBlock.useWithoutItem` ties the player's leashed mobs to it; the simulator has none.
            "FenceBlock" => false,
            "AbstractBedBlock" => {
                self.note(pos, "sleeping in a bed is not simulated");
                true
            }
            "LecternBlock" | "SignBlock" => {
                self.note(pos, "opens a screen, which is not simulated");
                true
            }
            // Game master blocks open their screens only for an operator.
            "CommandBlock" | "JigsawBlock" | "StructureBlock" | "TestBlock" | "TestInstanceBlock" => {
                if self.player.game_master {
                    self.note(pos, "opens a screen, which is not simulated");
                }
                self.player.game_master
            }
            c if SCREENS.contains(&c) => {
                self.note(pos, "opens a screen, which is not simulated");
                true
            }
            _ => false,
        }
    }

    /// `AbstractCandleBlock.extinguish`: `setLit(false)` with neighbour updates.
    fn extinguish(&mut self, pos: Pos, s: StateId) {
        self.set_block(pos, self.p.data.with(s, "lit", "false"), flag::ALL | flag::IMMEDIATE);
    }

    /// `CakeBlock.eat`: a bite, or the last bite takes the cake away.
    fn eat_cake(&mut self, pos: Pos, s: StateId) -> bool {
        if !self.player.hungry {
            return false;
        }
        let bites: i32 = self.p.data.get(s, "bites").and_then(|b| b.parse().ok()).unwrap_or(0);
        if bites < 6 {
            self.set_block(pos, self.p.data.with(s, "bites", &(bites + 1).to_string()), flag::ALL);
        } else {
            self.remove_block(pos, false);
        }
        true
    }

    /// `BellBlock.onHit` from a click: only the bell's sides ring it, and the bell's block entity
    /// sends a block event that sets it swinging.
    fn bell_hit(&mut self, pos: Pos, s: StateId, face: Dir, click_y: f64) -> bool {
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
        // `attemptToRing`: `BellBlockEntity.onHit` sends block event 1 with the clicked face.
        if self.bes.get(pos).is_some() {
            self.block_event(pos, self.block(s), 1, face as i32);
        }
        true
    }

    /// `ChiseledBookShelfBlock.useWithoutItem`: takes the book from the slot clicked.
    fn take_book(&mut self, pos: Pos, s: StateId, face: Dir, hit: [f64; 3]) -> bool {
        if self.bes.get(pos).is_none() {
            return false;
        }
        let facing = self.p.dir(s, P::Facing);
        // `SelectableSlotContainer.getHitSlot`: two rows of three on the front face.
        if face != facing {
            return false;
        }
        let at = pos.offset(face);
        let (rx, ry, rz) = (hit[0] - at.x as f64, hit[1] - at.y as f64, hit[2] - at.z as f64);
        let (x, y) = match face {
            Dir::North => ((1.0 - rx) as f32, ry as f32),
            Dir::South => (rx as f32, ry as f32),
            Dir::West => (rz as f32, ry as f32),
            Dir::East => ((1.0 - rz) as f32, ry as f32),
            _ => return false,
        };
        let section = |c: f32, n: i32| ((c * 16.0 / (16.0 / n as f32)).floor() as i32).clamp(0, n - 1);
        let slot = section(x, 3) + section(1.0 - y, 2) * 3;
        let key = format!("slot_{slot}_occupied");
        if self.p.data.get(s, &key) != Some("true") {
            return true;
        }
        // `removeBook`: the block entity's `removeItem`, then `updateState`.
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
                n = self.p.data.with(n, &format!("slot_{i}_occupied"), if occupied(self, i) { "true" } else { "false" });
            }
            self.set_block(pos, n, flag::ALL);
            self.note(pos, "the book taken goes to the player, which is not simulated");
        }
        true
    }

    /// `JukeboxBlock.useWithoutItem`: `JukeboxBlockEntity.popOutTheItem` throws the record out.
    fn eject_record(&mut self, pos: Pos, s: StateId) -> bool {
        if self.p.data.get(s, "has_record") != Some("true") || self.bes.get(pos).is_none() {
            return false;
        }
        let (record, playing) = match self.bes.get_mut(pos).and_then(|b| b.nbt.as_mut()) {
            Some(Nbt::Compound(m)) => (m.remove("RecordItem"), m.remove("ticks_since_song_started").is_some()),
            _ => (None, false),
        };
        let Some(record) = record.and_then(|r| self.stack_from_nbt(&r)) else { return true };
        let block = self.block(s);
        // `setTheItem(EMPTY)`: the block shows no record, and a song that was playing stops.
        if self.get(pos) == s {
            self.set_block(pos, self.p.data.with(s, "has_record", "false"), flag::CLIENTS);
        }
        if playing {
            self.update_neighbors_at(pos, block);
        }
        // RANDOM: `offsetRandomXZ(random, 0.7F)` moves the record by `(random.nextFloat() - 0.5F)
        // * 0.7F` on x and z; the smallest is -0.35.
        let at = [pos.x as f64 + 0.5 - 0.35, pos.y as f64 + 1.01, pos.z as f64 + 0.5 - 0.35];
        let i = self.spawn_least_random(at, &record.item, record.count);
        if let EntityKind::Item { stack, .. } = &mut self.entities[i].kind {
            *stack = record;
        }
        self.note(pos, "where the record pops out is drawn from the game's randomness; the simulator takes the least");
        // `onSongChanged`.
        self.update_neighbors_at(pos, block);
        true
    }

    /// `Block.popResource`: the item appears near the middle of the block.
    fn pop_resource(&mut self, pos: Pos, item: &str, count: u32) {
        // RANDOM: `Mth.nextDouble(random, -0.25, 0.25)` on each axis; the smallest is -0.25.
        // The item's height is 0.25, so it starts half of that lower.
        let at = [pos.x as f64 + 0.25, pos.y as f64 + 0.25 - 0.125, pos.z as f64 + 0.25];
        self.spawn_least_random(at, item, count);
        self.note(pos, "where a dropped item appears is drawn from the game's randomness; the simulator takes the least");
    }

    /// `new ItemEntity(level, x, y, z, stack)` with `setDefaultPickUpDelay`.
    fn spawn_least_random(&mut self, at: [f64; 3], item: &str, count: u32) -> usize {
        let max = self.p.data.item(item).map_or(64, |i| i.max_stack);
        let stack = Stack { item: item.to_string(), count, max, components: None };
        // RANDOM: the item's own `random.nextDouble() * 0.2 - 0.1` sideways on x and z; the
        // smallest is -0.1.
        self.add_entity(EntityKind::Item { stack, age: 0, pickup_delay: 10 }, at, [-0.1, 0.2, -0.1])
    }
}

fn slot_of(v: Option<&Nbt>) -> Option<i32> {
    match v {
        Some(Nbt::Byte(n)) => Some(*n as i32),
        Some(Nbt::Int(n)) => Some(*n),
        _ => None,
    }
}

//! What `Mob` does with its equipment and what spawning reads: `DifficultyInstance`,
//! `populateDefaultEquipmentSlots` and its enchantments, drop chances, dropping equipment on
//! death (`dropCustomDeathLoot`), picking up loot (`pickUpItem`, `equipItemIfPossible`), the sun
//! wearing a helmet down (`hurtAndBreak`), and turning into another type (`convertTo`,
//! `ConversionType.SINGLE`).

use crate::Sim;
use crate::enchant::Rng;
use crate::entity::EntityKind;
use crate::living::{DamageSource, Slot};
use crate::vibration::GameEvent;
use crate::world::Stack;
use rdk_core::Pos;
use rdk_core::nbt::{Nbt, from_snbt, to_snbt};

/// `DimensionType.MOON_BRIGHTNESS_PER_PHASE`.
const MOON_BRIGHTNESS: [f32; 8] = [1.0, 0.75, 0.5, 0.25, 0.0, 0.25, 0.5, 0.75];

/// `DifficultyInstance`: the world's difficulty and the effective one at a place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DifficultyInstance {
    /// `Difficulty.getId` of the base difficulty.
    pub base: i32,
    pub effective: f32,
}

impl DifficultyInstance {
    /// `new DifficultyInstance(base, totalGameTime, localGameTime, moonBrightness)`.
    pub fn new(base: i32, total_time: i64, local_time: i64, moon_brightness: f32) -> DifficultyInstance {
        // `calculateDifficulty`.
        let effective = if base == 0 {
            0.0
        } else {
            let hard = base == 3;
            let mut scale = 0.75f32;
            let global = ((total_time as f32 + -72000.0) / 1440000.0).clamp(0.0, 1.0) * 0.25;
            scale += global;
            let mut local = 0.0f32;
            local += (local_time as f32 / 3600000.0).clamp(0.0, 1.0) * if hard { 1.0 } else { 0.75 };
            local += (moon_brightness * 0.25).clamp(0.0, global);
            if base == 1 {
                local *= 0.5;
            }
            scale += local;
            base as f32 * scale
        };
        DifficultyInstance { base, effective }
    }

    /// `getSpecialMultiplier`.
    pub fn special_multiplier(&self) -> f32 {
        if self.effective < 2.0 {
            0.0
        } else if self.effective > 4.0 {
            1.0
        } else {
            (self.effective - 2.0) / 2.0
        }
    }
}

/// `Mob.getEquipmentForSlot(slot, type)`.
fn equipment_for_slot(slot: Slot, kind: i32) -> Option<&'static str> {
    let material = match kind {
        0 => "leather",
        1 => "copper",
        2 => "golden",
        3 => "chainmail",
        4 => "iron",
        5 => "diamond",
        _ => return None,
    };
    let piece = match slot {
        Slot::Head => "helmet",
        Slot::Chest => "chestplate",
        Slot::Legs => "leggings",
        Slot::Feet => "boots",
        _ => return None,
    };
    let all: &[&'static str] = &[
        "minecraft:leather_helmet",
        "minecraft:copper_helmet",
        "minecraft:golden_helmet",
        "minecraft:chainmail_helmet",
        "minecraft:iron_helmet",
        "minecraft:diamond_helmet",
        "minecraft:leather_chestplate",
        "minecraft:copper_chestplate",
        "minecraft:golden_chestplate",
        "minecraft:chainmail_chestplate",
        "minecraft:iron_chestplate",
        "minecraft:diamond_chestplate",
        "minecraft:leather_leggings",
        "minecraft:copper_leggings",
        "minecraft:golden_leggings",
        "minecraft:chainmail_leggings",
        "minecraft:iron_leggings",
        "minecraft:diamond_leggings",
        "minecraft:leather_boots",
        "minecraft:copper_boots",
        "minecraft:golden_boots",
        "minecraft:chainmail_boots",
        "minecraft:iron_boots",
        "minecraft:diamond_boots",
    ];
    let want = format!("minecraft:{material}_{piece}");
    all.iter().copied().find(|s| *s == want)
}

/// The item's components as a compound.
pub(crate) fn components(st: &Stack) -> std::collections::HashMap<String, Nbt> {
    match st.components.as_deref().map(from_snbt) {
        Some(Ok(Nbt::Compound(m))) => m.into_iter().collect(),
        _ => Default::default(),
    }
}

fn set_components(st: &mut Stack, comps: std::collections::HashMap<String, Nbt>) {
    st.components = if comps.is_empty() { None } else { Some(to_snbt(&Nbt::Compound(comps.into_iter().collect()))) };
}

/// The `DAMAGE` component of a stack, 0 with none: `getDamageValue` of one no more worn than it
/// can be.
pub fn damage_value(st: &Stack) -> i32 {
    components(st).get("minecraft:damage").and_then(crate::spawner::nbt_int).unwrap_or(0)
}

/// The number of enchantments on a stack, for `canReplaceEqualItem`.
fn enchantment_count(st: &Stack) -> usize {
    match components(st).get("minecraft:enchantments") {
        Some(Nbt::Compound(m)) => m.len(),
        _ => 0,
    }
}

/// `ItemStack.isDamageableItem`: it has a most damage and a damage, its own or its item's, and is
/// not unbreakable.
pub(crate) fn damageable(sim: &Sim, st: &Stack) -> bool {
    let c = components(st);
    let wears = sim.p.data.item(&st.item).is_some_and(|i| i.max_damage > 0) && !c.contains_key("!minecraft:damage");
    sim.max_damage(st) > 0 && (wears || c.contains_key("minecraft:damage")) && !c.contains_key("minecraft:unbreakable")
}

/// The slot an item's `EQUIPPABLE` component names, from the gear table; `None` for an item
/// without one.
pub(crate) fn equippable_slot(item: &str) -> Option<Slot> {
    crate::living::tables::GEAR.iter().find(|g| g.item == item).and_then(|g| Slot::parse(g.slot)).filter(|_| {
        // Items the table lists only for their modifiers have no `EQUIPPABLE`.
        !matches!(item, "minecraft:trident" | "minecraft:mace")
    })
}

impl Sim {
    /// `ItemStack.getMaxDamage`: the stack's own `MAX_DAMAGE`, or its item's.
    pub(crate) fn max_damage(&self, st: &Stack) -> i32 {
        let c = components(st);
        match c.get("minecraft:max_damage").and_then(crate::spawner::nbt_int) {
            Some(n) => n,
            None if c.contains_key("!minecraft:max_damage") => 0,
            None => self.p.data.item(&st.item).map_or(0, |it| it.max_damage),
        }
    }

    /// `ItemStack.getDamageValue`: never more than the most.
    pub(crate) fn damage_value(&self, st: &Stack) -> i32 {
        damage_value(st).clamp(0, self.max_damage(st))
    }

    /// `ItemStack.setDamageValue`. The item's own value, 0 for one that wears, is no component of
    /// the stack.
    pub(crate) fn set_damage_value(&self, st: &mut Stack, damage: i32) {
        let damage = damage.clamp(0, self.max_damage(st));
        let mut c = components(st);
        c.remove("!minecraft:damage");
        if damage == 0 && self.p.data.item(&st.item).is_some_and(|i| i.max_damage > 0) {
            c.remove("minecraft:damage");
        } else {
            c.insert("minecraft:damage".into(), Nbt::Int(damage));
        }
        set_components(st, c);
    }

    /// `Equippable.canBeEquippedBy`: the entity types an item's `allowedEntities` names, hard-coded
    /// from `Items` and `Equippable`; any type for the rest.
    pub(crate) fn equippable_allows(&self, st: &Stack, i: usize) -> bool {
        let id = st.item.as_str();
        let ty = self.living(i).id.as_str();
        if id == "minecraft:saddle" {
            self.entity_type_is(i, "minecraft:can_equip_saddle")
        } else if id.ends_with("_horse_armor") {
            self.entity_type_is(i, "minecraft:can_wear_horse_armor")
        } else if id.ends_with("_harness") {
            self.entity_type_is(i, "minecraft:can_equip_harness")
        } else if id.ends_with("nautilus_armor") {
            self.entity_type_is(i, "minecraft:can_wear_nautilus_armor")
        } else if id == "minecraft:wolf_armor" {
            ty == "minecraft:wolf"
        } else if crate::mob::goals::item_in_tag(self, st, "minecraft:wool_carpets") {
            // `Equippable.llamaSwag`.
            matches!(ty, "minecraft:llama" | "minecraft:trader_llama")
        } else {
            true
        }
    }

    /// `canUseSlot`: an armor stand has no body or saddle slot and none it has disabled
    /// (`isDisabled`: by its bits, and the hands unless it shows its arms); a mob as its type
    /// says; anything else uses every slot.
    pub(crate) fn living_can_use_slot(&self, i: usize, slot: Slot) -> bool {
        if let Some(a) = &self.living(i).armor_stand {
            // `EquipmentSlot.getFilterBit(0)`.
            let bit = match slot {
                Slot::MainHand => 0,
                Slot::OffHand => 5,
                Slot::Feet => 1,
                Slot::Legs => 2,
                Slot::Chest => 3,
                Slot::Head => 4,
                Slot::Body => 6,
                Slot::Saddle => 7,
            };
            let hand = matches!(slot, Slot::MainHand | Slot::OffHand);
            let disabled = a.disabled_slots & (1 << bit) != 0 || hand && !a.show_arms;
            return !matches!(slot, Slot::Body | Slot::Saddle) && !disabled;
        }
        if self.is_mob(i) {
            return self.mob_kind(i).can_use_slot(self, i, slot);
        }
        true
    }

    /// `Mob.hasValidEquippableItemForSlot`: a saddle or harness must fit the slot and the mob.
    pub(crate) fn has_valid_equippable_item_for_slot(&self, i: usize, slot: Slot) -> bool {
        let Some(st) = self.living(i).item(slot) else { return false };
        self.living_can_use_slot(i, slot)
            && match equippable_slot(&st.item) {
                Some(s) => s == slot && self.equippable_allows(st, i),
                None => slot == Slot::MainHand,
            }
    }

    /// `LivingEntity.canEquipWithDispenser`: an entity alive and not watching takes an
    /// equippable item into its slot when it can use that slot, the item may go on its type,
    /// the slot is empty, and `canDispenserEquipIntoSlot` lets it.
    pub(crate) fn can_equip_with_dispenser(&self, i: usize, st: &Stack) -> bool {
        if !self.is_alive(i) || self.is_spectator(i) {
            return false;
        }
        // Every `Equippable` the game makes is `dispensable`.
        let Some(slot) = equippable_slot(&st.item) else { return false };
        if !self.living_can_use_slot(i, slot) || !self.equippable_allows(st, i) {
            return false;
        }
        let empty = self.living(i).item(slot).is_none_or(|s| s.count == 0);
        empty && (!self.is_mob(i) || self.mob_kind(i).can_dispenser_equip_into_slot(self, i, slot))
    }

    /// `ServerLevel.getCurrentDifficultyAt(pos)`: the overworld clock, the chunk's inhabited
    /// time and the moon.
    pub fn current_difficulty_at(&self, pos: Pos) -> DifficultyInstance {
        let clock = self.clock();
        let (local, moon) = if self.has_chunk_at(pos) {
            (self.inhabited_time(pos.x >> 4, pos.z >> 4), self.moon_brightness())
        } else {
            (0, 0.0)
        };
        DifficultyInstance::new(self.difficulty_id(), clock, local, moon)
    }

    /// `ServerLevel.getMoonBrightness`: by the phase the overworld's `moon` timeline holds (phase
    /// `n` from tick `24000 * n` of an eight-day period), or the full moon the attribute
    /// `MOON_PHASE` is in a dimension without that timeline.
    pub fn moon_brightness(&self) -> f32 {
        let overworld = self.dimension() == crate::Dimension::Overworld;
        MOON_BRIGHTNESS[if overworld { (self.clock().rem_euclid(24000 * 8) / 24000) as usize } else { 0 }]
    }

    /// `ChunkAccess.getInhabitedTime`: how many ticks a player has been near the chunk.
    pub fn inhabited_time(&self, cx: i32, cz: i32) -> i64 {
        self.inhabited.get(&(cx, cz)).copied().unwrap_or(0)
    }

    /// `ChunkAccess.setInhabitedTime`, as a saved chunk's `InhabitedTime` loads.
    pub fn set_inhabited_time(&mut self, cx: i32, cz: i32, ticks: i64) {
        self.inhabited.insert((cx, cz), ticks);
    }

    /// `ServerChunkCache.tickSpawningChunk`'s `incrementInhabitedTime`, for every chunk whose
    /// middle is within 128 blocks of a player who is no spectator
    /// (`ChunkMap.playerIsCloseEnoughForSpawning`).
    pub(crate) fn count_inhabited_time(&mut self) {
        let players: Vec<[f64; 3]> = (0..self.entities.len())
            .filter(|&j| self.entities[j].alive && self.is_player(j) && !self.is_spectator(j))
            .map(|j| self.entities[j].pos)
            .collect();
        let mut near = std::collections::BTreeSet::new();
        for p in players {
            let (cx, cz) = ((p[0].floor() as i32) >> 4, (p[2].floor() as i32) >> 4);
            // `naturalSpawnChunkCounter`: chunks up to 8 away.
            for x in cx - 8..=cx + 8 {
                for z in cz - 8..=cz + 8 {
                    let (dx, dz) = ((x * 16 + 8) as f64 - p[0], (z * 16 + 8) as f64 - p[2]);
                    if dx * dx + dz * dz < 16384.0 {
                        near.insert((x, z));
                    }
                }
            }
        }
        for c in near {
            *self.inhabited.entry(c).or_insert(0) += 1;
        }
    }

    /// `getRemainingFireTicks` of entity `uid`; 0 for one that is gone.
    pub fn entity_fire(&self, uid: u64) -> i32 {
        self.index_of(uid).map_or(0, |i| self.entities[i].fire)
    }

    /// `Mob.setDropChance`.
    pub fn mob_set_drop_chance(&mut self, i: usize, slot: Slot, chance: f32) {
        self.mob_mut(i).drop_chances[slot as usize] = chance;
    }

    /// `Mob.setGuaranteedDrop`: `DropChances.PRESERVE_ITEM_DROP_CHANCE`.
    pub fn mob_set_guaranteed_drop(&mut self, i: usize, slot: Slot) {
        self.mob_set_drop_chance(i, slot, 2.0);
    }

    /// `Mob.equip(EquipmentTable)`: the stacks a spawn data's `equipment` table gives go on, each
    /// in the slot `resolveSlot` finds while that slot is not yet filled by the table. A slot of
    /// `slot_drop_chances`, or every slot for one number, takes its drop chance.
    pub(crate) fn mob_equip(&mut self, i: usize, table: Option<&Nbt>) {
        let Some(Nbt::Compound(table)) = table else { return };
        let Some(Nbt::String(id)) = table.get("loot_table") else { return };
        let id = if id.contains(':') { id.clone() } else { format!("minecraft:{id}") };
        let chances = table.get("slot_drop_chances");
        let chance = |slot: Slot| match chances? {
            Nbt::Compound(m) => crate::load::number(m.get(slot.name())?),
            all => crate::load::number(all),
        };
        // `createEquipmentParams`.
        let params = crate::loot::LootParams {
            entity: true,
            this: Some(i),
            at: Some(self.entities[i].pos),
            ..crate::loot::LootParams::origin(self.entities[i].block_pos())
        };
        let mut filled: Vec<Slot> = Vec::new();
        for st in self.loot_table(&id, &params) {
            if st.count == 0 || st.item == "minecraft:air" {
                continue;
            }
            let own = match crate::loot::component(&st, "minecraft:equippable") {
                Some(Nbt::Compound(e)) => match e.get("slot") {
                    Some(Nbt::String(s)) => Slot::parse(s),
                    _ => None,
                },
                _ => equippable_slot(&st.item),
            };
            let slot = own.unwrap_or(Slot::MainHand);
            if filled.contains(&slot) {
                continue;
            }
            // `EquipmentSlot.limit`: one of anything but what is held.
            let count = if matches!(slot, Slot::MainHand | Slot::OffHand) { st.count } else { 1 };
            self.mob_set_item_slot(i, slot, Some(Stack { count, ..st }));
            if let Some(chance) = chance(slot) {
                self.mob_set_drop_chance(i, slot, chance as f32);
            }
            filled.push(slot);
        }
    }

    /// `setItemSlot` and `onEquipItem`, then what the type's own `setItemSlot` adds.
    pub fn mob_set_item_slot(&mut self, i: usize, slot: Slot, stack: Option<Stack>) {
        let old = std::mem::replace(&mut self.living_mut(i).equipment[slot as usize], stack.clone());
        self.living_on_equip_item(i, slot, old.as_ref(), stack.as_ref());
        let kind = self.mob_kind(i);
        kind.on_equip_item(self, i, slot);
    }

    /// `LivingEntity.setItemSlot` for any living entity: a mob's type may add to it.
    pub(crate) fn living_set_item_slot(&mut self, i: usize, slot: Slot, stack: Option<Stack>) {
        if self.is_mob(i) {
            self.mob_set_item_slot(i, slot, stack);
            return;
        }
        let old = std::mem::replace(&mut self.living_mut(i).equipment[slot as usize], stack.clone());
        self.living_on_equip_item(i, slot, old.as_ref(), stack.as_ref());
    }

    /// `LivingEntity.onEquipItem`: once past its first tick, a new item (by kind and
    /// components) plays its equip sound when it is equippable in that slot, whose seed is
    /// drawn from the entity's generator unless it is silent, and makes an `equip` game event
    /// (`unequip` for an item that is not equippable or none); a player makes one only for
    /// armor. A spectator does neither.
    pub(crate) fn living_on_equip_item(&mut self, i: usize, slot: Slot, old: Option<&Stack>, new: Option<&Stack>) {
        let (old, new) = (old.filter(|s| s.count > 0), new.filter(|s| s.count > 0));
        let same = match (old, new) {
            (None, None) => true,
            (Some(a), Some(b)) => a.item == b.item && a.components == b.components,
            _ => false,
        };
        if same || self.entities[i].first_tick || self.is_spectator(i) {
            return;
        }
        let own = new.and_then(|s| equippable_slot(&s.item));
        if !self.living(i).silent && own == Some(slot) {
            // RANDOM: `playSeededSound(..., this.random.nextLong())`.
            self.entities[i].random.next_long();
        }
        let player = self.player_state(i).is_some();
        if !player || matches!(slot, Slot::Feet | Slot::Legs | Slot::Chest | Slot::Head) {
            let ev = if own.is_some() { GameEvent::Equip } else { GameEvent::Unequip };
            self.entity_event(i, ev, None);
        }
    }

    /// `Mob.populateDefaultEquipmentSlots`: now and then armor of a drawn material, the head
    /// first, from `random` (the level's in `finalizeSpawn`).
    pub fn mob_populate_default_armor(&mut self, i: usize, diff: &DifficultyInstance) {
        // RANDOM: `random.nextFloat() < 0.15F * difficulty.getSpecialMultiplier()`.
        if self.random.next_float() < 0.15 * diff.special_multiplier() {
            // RANDOM: `random.nextInt(3)`.
            let mut kind = self.random.next_int(3);
            for _ in 1..=3 {
                // RANDOM: `random.nextFloat() < 0.1087F`, three times.
                if self.random.next_float() < 0.1087 {
                    kind += 1;
                }
            }
            let partial = if self.difficulty_id() == 3 { 0.1 } else { 0.25 };
            let mut first = true;
            for slot in [Slot::Head, Slot::Chest, Slot::Legs, Slot::Feet] {
                // RANDOM: `random.nextFloat() < partialChance`, after the first slot.
                if !first && self.random.next_float() < partial {
                    break;
                }
                first = false;
                if self.living(i).item(slot).is_none()
                    && let Some(item) = equipment_for_slot(slot, kind)
                {
                    self.mob_set_item_slot(i, slot, Some(self.stack_of(item)));
                }
            }
        }
    }

    /// `Mob.populateDefaultEquipmentEnchantments`: `enchantSpawnedWeapon` (a quarter of the
    /// special multiplier), then `enchantSpawnedArmor` for feet, legs, chest and head (half).
    pub fn mob_populate_default_enchantments(&mut self, i: usize, diff: &DifficultyInstance) {
        self.mob_enchant_spawned(i, Slot::MainHand, 0.25, diff);
        for slot in [Slot::Feet, Slot::Legs, Slot::Chest, Slot::Head] {
            self.mob_enchant_spawned(i, slot, 0.5, diff);
        }
    }

    /// `Mob.enchantSpawnedEquipment`.
    fn mob_enchant_spawned(&mut self, i: usize, slot: Slot, chance: f32, diff: &DifficultyInstance) {
        if self.living(i).item(slot).is_none() {
            return;
        }
        // RANDOM: `random.nextFloat() < chance * difficulty.getSpecialMultiplier()`.
        if self.random.next_float() < chance * diff.special_multiplier() {
            self.mob_enchant_from_provider(i, slot, "minecraft:mob_spawn_equipment", diff.special_multiplier(), Rng::Level);
        }
    }

    /// `EnchantmentHelper.enchantItemFromProvider` on the item in `slot`, then `setItemSlot`
    /// with the same stack (no equip sound: it is the same item).
    pub(crate) fn mob_enchant_from_provider(&mut self, i: usize, slot: Slot, provider: &str, special: f32, r: Rng) {
        let Some(mut st) = self.living(i).item(slot).cloned() else { return };
        let p = self.entities[i].block_pos();
        self.ench_from_provider(&mut st, provider, special, r, p);
        self.living_mut(i).equipment[slot as usize] = Some(st);
    }

    /// `Mob.dropCustomDeathLoot`: each piece of equipment with a drop chance drops if the kill
    /// was a player's or the piece is kept (chance over 1), on a draw; a piece that is not kept
    /// comes off worn by a drawn amount.
    pub(crate) fn mob_drop_custom_death_loot(&mut self, i: usize, src: &DamageSource, killed_by_player: bool) {
        for slot in Slot::ALL {
            let chance = self.mob(i).drop_chances[slot as usize];
            if chance == 0.0 {
                continue;
            }
            let preserve = chance > 1.0;
            // `processEquipmentDropChance` with the living killer (looting).
            let chance = match src.causing.and_then(|u| self.met(u)).filter(|&by| self.is_living(by)) {
                Some(by) => self.ench_equipment_drop_chance(by, src, chance),
                None => chance,
            };
            let Some(mut st) = self.living(i).item(slot).cloned().filter(|s| s.count > 0) else { continue };
            // `PREVENT_EQUIPMENT_DROP` (curse of vanishing).
            if self.ench_has(&st, "minecraft:prevent_equipment_drop") {
                continue;
            }
            if !(killed_by_player || preserve) {
                continue;
            }
            // RANDOM: `this.random.nextFloat() < dropChance`.
            if self.entities[i].random.next_float() >= chance {
                continue;
            }
            if !preserve && damageable(self, &st) {
                let max = self.max_damage(&st);
                let r = &mut self.entities[i].random;
                // RANDOM: `random.nextInt(1 + random.nextInt(Math.max(max - 3, 1)))`, inner first.
                let inner = r.next_int((max - 3).max(1));
                let worn = r.next_int(1 + inner);
                self.set_damage_value(&mut st, max - worn);
            }
            let at = self.entities[i].pos;
            self.mob_spawn_at_location(i, st, 0.0);
            // `setItemSlot(slot, EMPTY)`: `onEquipItem` sends out `unequip`.
            self.living_mut(i).equipment[slot as usize] = None;
            let uid = self.entities[i].uid;
            let ctx = crate::vibration::Context::of(Some(crate::vibration::Source::Entity(uid)), None);
            self.game_event(crate::vibration::GameEvent::Unequip, at, ctx);
        }
    }

    /// `ItemStack.hurtAndBreak(amount, level, null, onBreak)` of an item no one holds, as a
    /// dispenser's shears or brush: the change goes through its enchantments
    /// (`processDurabilityChange`, unbreaking), its damage goes up, at most to its most, and at
    /// its most it breaks (one fewer).
    pub(crate) fn hurt_and_break_unowned(&mut self, st: &mut Stack, amount: i32, at: Pos) {
        if !damageable(self, st) || amount <= 0 {
            return;
        }
        let c = [at.x as f64 + 0.5, at.y as f64 + 0.5, at.z as f64 + 0.5];
        let amount = self.ench_durability_change(st, amount, c);
        if amount == 0 {
            return;
        }
        let max = self.max_damage(&st);
        let d = (self.damage_value(st) + amount).clamp(0, max);
        self.set_damage_value(st, d);
        if d >= max {
            st.count = st.count.saturating_sub(1);
        }
    }

    /// `LivingEntity.onEquippedItemBroken`: `stopLocationBasedEffects` of the broken item, its
    /// attribute modifiers off, then its enchantments' active effects.
    pub(crate) fn equipped_item_broken(&mut self, i: usize, slot: Slot, broken: &Stack) {
        for (attr, id, _, _) in self.item_modifiers(broken, slot) {
            self.living_mut(i).attributes.remove_modifier(&attr, &id);
        }
        for (attr, m) in self.ench_attribute_modifiers(broken, slot) {
            self.living_mut(i).attributes.remove_modifier(&attr, &m.id);
        }
        self.ench_stop_item(i, slot, broken);
        self.award_stat(i, "broken", &broken.item, 1);
    }

    /// `ItemStack.hurtAndBreak(amount, owner, slot)` of a mob's own equipment: the change goes
    /// through its enchantments (unbreaking draws on the level's generator); at its most damage
    /// it breaks, and a broken item stops its location based enchantment effects.
    pub(crate) fn mob_hurt_equipment(&mut self, i: usize, slot: Slot, amount: i32) {
        let Some(mut st) = self.living(i).item(slot).cloned() else { return };
        if !damageable(self, &st) || amount <= 0 {
            return;
        }
        let at = self.entities[i].pos;
        let amount = self.ench_durability_change(&st, amount, at);
        if amount == 0 {
            return;
        }
        let max = self.max_damage(&st);
        let d = (self.damage_value(&st) + amount).clamp(0, max);
        self.set_damage_value(&mut st, d);
        if d >= max {
            // `isBroken`: the stack shrinks; `onEquippedItemBroken` tells clients and stops the
            // broken item's modifiers and location based enchantment effects.
            let broken = st.clone();
            self.equipped_item_broken(i, slot, &broken);
            st.count -= 1;
            let left = if st.count > 0 { Some(st) } else { None };
            self.living_mut(i).equipment[slot as usize] = left;
        } else {
            self.living_mut(i).equipment[slot as usize] = Some(st);
        }
    }

    /// `Mob.pickUpItem`: the item goes on if it can (`equipItemIfPossible`), and the item
    /// entity keeps what is left.
    pub(crate) fn mob_pick_up_item_default(&mut self, i: usize, item: usize) {
        let EntityKind::Item { stack, .. } = &self.entities[item].kind else { return };
        let stack = stack.clone();
        let uid = self.entities[item].uid;
        let Some(taken) = self.mob_equip_item_if_possible(i, stack.clone()) else { return };
        let Some(k) = self.index_of(uid) else { return };
        let left = stack.count - taken.count;
        if let EntityKind::Item { stack, .. } = &mut self.entities[k].kind {
            stack.count = left;
        }
        if left == 0 {
            self.entities[k].alive = false;
        }
    }

    /// `Mob.equipItemIfPossible`: the item's slot (the main hand for one without one), taking
    /// the place of what is there if better; what was there may drop, on a draw.
    pub fn mob_equip_item_if_possible(&mut self, i: usize, stack: Stack) -> Option<Stack> {
        let own = equippable_slot(&stack.item);
        // `getEquipmentSlotForItem` and `isEquippableInSlot`: the body and saddle slots take
        // only items made for other types (`Equippable.allowedEntities`).
        let mut slot = own.unwrap_or(Slot::MainHand);
        if matches!(slot, Slot::Body | Slot::Saddle) {
            return None;
        }
        let kind = self.mob_kind(i);
        let mut current = self.living(i).item(slot).cloned();
        let mut can_replace = match &current {
            None => true,
            Some(c) => kind.can_replace_current_item(self, i, &stack, c, slot),
        };
        if slot.is_armor() && !can_replace {
            slot = Slot::MainHand;
            current = self.living(i).item(slot).cloned();
            can_replace = current.is_none();
        }
        if !(can_replace && kind.can_hold_item(self, i, &stack)) {
            return None;
        }
        let chance = self.mob(i).drop_chances[slot as usize];
        if let Some(c) = current {
            // RANDOM: `Math.max(this.random.nextFloat() - 0.1F, 0.0F) < dropChance`.
            if (self.entities[i].random.next_float() - 0.1).max(0.0) < chance {
                self.mob_spawn_at_location(i, c, 0.0);
            }
        }
        // `EquipmentSlot.limit`: one in an armor slot.
        let mut to_equip = stack;
        if slot.is_armor() {
            to_equip.count = to_equip.count.min(1);
        }
        self.mob_set_item_slot(i, slot, Some(to_equip.clone()));
        self.mob_set_guaranteed_drop(i, slot);
        self.mob_mut(i).persistent = true;
        Some(to_equip)
    }

    /// `Mob.canReplaceCurrentItem` with the type's preferred weapons.
    pub fn mob_can_replace_current_item(&self, i: usize, new: &Stack, current: &Stack, slot: Slot) -> bool {
        // `getApproximateAttributeWith`: the mob's base value of the attribute (nothing if it
        // has none) with the stack's modifiers in the slot.
        let attr = |st: &Stack, a: &str| -> f64 {
            let attrs = &self.living(i).attributes;
            let base = if attrs.has(a) { attrs.base(a) } else { 0.0 };
            self.item_attribute_with(st, a, base, slot)
        };
        if slot.is_armor() {
            // `compareArmor`.
            if self.ench_has(current, "minecraft:prevent_armor_change") {
                return false;
            }
            let (nd, od) = (attr(new, "minecraft:armor"), attr(current, "minecraft:armor"));
            if nd != od {
                return nd > od;
            }
            let (nt, ot) = (attr(new, "minecraft:armor_toughness"), attr(current, "minecraft:armor_toughness"));
            if nt != ot {
                return nt > ot;
            }
            return self.can_replace_equal_item(new, current);
        }
        if slot != Slot::MainHand {
            return false;
        }
        // `compareWeapons`.
        if let Some(tag) = self.mob_kind(i).preferred_weapon_tag(self, i) {
            let is = |st: &Stack| super::goals::item_in_tag(self, st, tag);
            if is(current) && !is(new) {
                return false;
            }
            if !is(current) && is(new) {
                return true;
            }
        }
        let (n, o) = (attr(new, "minecraft:attack_damage"), attr(current, "minecraft:attack_damage"));
        if n != o { n > o } else { self.can_replace_equal_item(new, current) }
    }

    /// `Mob.canReplaceEqualItem`: more enchantments, then less damage, then a custom name.
    fn can_replace_equal_item(&self, new: &Stack, current: &Stack) -> bool {
        let (n, c) = (enchantment_count(new), enchantment_count(current));
        if n != c {
            return n > c;
        }
        let (nd, cd) = (self.damage_value(new), self.damage_value(current));
        if nd != cd {
            return nd < cd;
        }
        components(new).contains_key("minecraft:custom_name") && !components(current).contains_key("minecraft:custom_name")
    }

    /// `Mob.convertTo(type, ConversionParams.single(this, keepEquipment, preserveCanPickUpLoot),
    /// reason, ...)` up to `afterConversion`: makes the new mob (its constructor's draws), takes
    /// this one's place, riders, vehicle, equipment and the rest (`ConversionType.SINGLE`), and
    /// returns its index; the caller finishes it and then calls [`Sim::mob_finish_conversion`].
    pub fn mob_convert_to(&mut self, i: usize, id: &str, keep_equipment: bool, preserve_loot: bool) -> Option<usize> {
        if !self.entities[i].alive {
            return None;
        }
        let from_uid = self.entities[i].uid;
        let at = self.entities[i].pos;
        let opts = super::MobOptions { reason: None, ..Default::default() };
        let uid = self.summon_mob(id, at, &opts)?;
        let i = self.index_of(from_uid)?;
        let t = self.index_of(uid)?;
        // `copyPosition` and the speed.
        let (yr, xr) = (self.living(i).y_rot, self.living(i).x_rot);
        self.entities[t].old_pos = self.entities[i].old_pos;
        self.entities[t].vel = self.entities[i].vel;
        {
            let l = self.living_mut(t);
            l.y_rot = yr;
            l.x_rot = xr;
            l.y_rot_o = yr;
            l.x_rot_o = xr;
        }
        if let Some(first) = self.entities[i].passengers.first().copied()
            && let Some(p) = self.index_of(first)
        {
            self.entity_stop_riding(p);
            self.entity_start_riding(p, t, false);
        }
        if let Some(v) = self.entities[i].vehicle.and_then(|u| self.index_of(u)) {
            self.entity_stop_riding(i);
            self.entity_start_riding(t, v, false);
        }
        if keep_equipment {
            for slot in Slot::ALL {
                // `setItemSlot(slot, item.copyAndClear())`, which a skeleton reassesses its
                // weapon goal on.
                if let Some(st) = self.living_mut(i).equipment[slot as usize].take().filter(|s| s.count > 0) {
                    let chance = self.mob(i).drop_chances[slot as usize];
                    self.mob_set_item_slot(t, slot, Some(st));
                    self.mob_set_drop_chance(t, slot, chance);
                }
            }
        }
        self.entities[t].fall_distance = self.entities[i].fall_distance;
        // The new mob does not burn: `setSharedFlagOnFire` only shows it so until its next tick.
        let (hurt_time, body) = (self.living(i).hurt_time, self.living(i).y_body_rot);
        self.living_mut(t).last_hurt_by_player_time = self.living(i).last_hurt_by_player_time;
        self.living_mut(t).hurt_time = hurt_time;
        self.living_mut(t).y_body_rot = body;
        self.entities[t].on_ground = self.entities[i].on_ground;
        if let Some(h) = self.mob(i).leash_holder.and_then(|u| self.index_of(u)) {
            self.leash_to(t, h);
        }
        // `convertCommon`.
        let absorption = self.living(i).absorption;
        self.living_mut(t).set_absorption(absorption);
        let effects = self.living(i).effects.clone();
        for e in effects {
            self.living_add_effect(t, e);
        }
        if self.living(i).is_baby() {
            let kind = self.mob_kind(t);
            kind.set_baby(self, t, true);
        }
        if self.mob(i).ageable && self.mob(t).ageable {
            let (a, fa, ft) = (self.mob(i).age, self.mob(i).forced_age, self.mob(i).forced_age_timer);
            self.mob_set_age(t, a);
            self.mob_mut(t).forced_age = fa;
            self.mob_mut(t).forced_age_timer = ft;
        }
        let m = self.mob(i).clone_basics();
        {
            let tm = self.mob_mut(t);
            if preserve_loot {
                tm.can_pick_up_loot = m.0;
            }
            tm.left_handed = m.1;
            tm.no_ai = m.2;
            if m.3 {
                tm.persistent = true;
            }
        }
        self.mob_mut(t).named = self.mob(i).named;
        // `COMPONENTS_TO_COPY`, and whether the name shows.
        for k in ["CustomName", "CustomNameVisible", "data"] {
            if let Some(v) = self.entities[i].rest.get(k).cloned() {
                self.entities[t].rest.insert(k.into(), v);
            }
        }
        let (inv, ng, silent) = (self.living(i).invulnerable, self.living(i).no_gravity, self.living(i).silent);
        let invt = self.entities[i].invulnerable_time;
        {
            let l = self.living_mut(t);
            l.invulnerable = inv;
            l.no_gravity = ng;
            l.silent = silent;
        }
        self.entities[t].invulnerable_time = invt;
        self.entities[t].portal_cooldown = self.entities[i].portal_cooldown;
        for tag in self.entities[i].tags.clone() {
            if !self.entities[t].tags.contains(&tag) {
                self.entities[t].tags.push(tag);
            }
        }
        let from_kind = self.mob_kind(i);
        let to_kind = self.mob_kind(t);
        if from_kind.can_break_doors(self, i) {
            to_kind.set_can_break_doors(self, t, true);
        }
        self.share_team(i, t);
        Some(t)
    }

    /// The end of `convertTo`: the new mob joins the level (here it already has: it goes
    /// last), and the old one is discarded.
    pub fn mob_finish_conversion(&mut self, from_uid: u64, to_uid: u64) {
        if let Some(t) = self.index_of(to_uid) {
            let e = self.entities.remove(t);
            self.entities.push(e);
        }
        if let Some(i) = self.index_of(from_uid) {
            self.remove_entity(i);
        }
    }

    /// Puts the entities a mob's `finalizeSpawn` added to the level (from index `first_new`
    /// on) before the mob, as the game adds the mob itself only after `finalizeSpawn`.
    pub(crate) fn mob_spawned_after(&mut self, uid: u64, first_new: usize) {
        let Some(i) = self.index_of(uid) else { return };
        if i >= first_new || first_new >= self.entities.len() {
            return;
        }
        let added = self.entities.split_off(first_new);
        let at = self.index_of(uid).unwrap_or(i);
        for (n, e) in added.into_iter().enumerate() {
            self.entities.insert(at + n, e);
        }
    }

    /// `ItemStack.isBroken`: worn through, which only a loaded item is.
    pub(crate) fn is_broken(&self, st: &Stack) -> bool {
        let max = self.max_damage(st);
        max > 0 && self.damage_value(st) >= max
    }

    /// `Entity.spawnAtLocation(level, stack, yOffset)`, which drops no broken item.
    pub(crate) fn mob_spawn_at_location(&mut self, i: usize, stack: Stack, y_offset: f32) {
        if self.is_broken(&stack) {
            return;
        }
        let p = self.entities[i].pos;
        self.spawn_item([p[0], p[1] + y_offset as f64, p[2]], stack, 10);
    }
}

impl super::MobState {
    /// `canPickUpLoot`, `isLeftHanded`, `isNoAi` and `isPersistenceRequired`.
    fn clone_basics(&self) -> (bool, bool, bool, bool) {
        (self.can_pick_up_loot, self.left_handed, self.no_ai, self.persistent)
    }
}

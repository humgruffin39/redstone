//! What a player keeps and takes in: its `Inventory` (36 slots, the selected one being the main
//! hand, then the armor and the off hand), its `FoodData`, its experience, and what its own
//! tick touches (`Player.aiStep`'s `touch`): items and arrows it picks up, experience orbs it
//! takes (mending first), cube mobs and pufferfish that hurt it.

use crate::Sim;
use crate::entity::EntityKind;
use crate::living::{DamageSource, Slot};
use crate::world::Stack;

/// `Inventory`: the 36 slots of `items` (the hotbar is 0 to 8) and the selected one. The
/// selected slot's item is kept as the player's main hand item; its place here stays empty.
#[derive(Clone, Debug)]
pub struct Inventory {
    pub items: Vec<Option<Stack>>,
    pub selected: usize,
}

impl Default for Inventory {
    fn default() -> Inventory {
        Inventory { items: vec![None; 36], selected: 0 }
    }
}

/// `FoodData`: food level, saturation, exhaustion and the regeneration timer.
#[derive(Clone, Copy, Debug)]
pub struct FoodData {
    pub food_level: i32,
    pub saturation: f32,
    pub exhaustion: f32,
    pub tick_timer: i32,
}

impl Default for FoodData {
    fn default() -> FoodData {
        FoodData { food_level: 20, saturation: 5.0, exhaustion: 0.0, tick_timer: 0 }
    }
}

impl FoodData {
    /// `eat(foodLevelModifier, saturationModifier)`: the saturation is twice their product.
    pub fn eat(&mut self, food: i32, saturation_modifier: f32) {
        self.add(food, food as f32 * saturation_modifier * 2.0);
    }

    /// `add(food, saturation)`: up to 20, with no more saturation than food.
    pub fn add(&mut self, food: i32, saturation: f32) {
        self.food_level = (food + self.food_level).clamp(0, 20);
        self.saturation = (saturation + self.saturation).clamp(0.0, self.food_level as f32);
    }

    /// `addExhaustion`: at most 40.
    pub fn add_exhaustion(&mut self, amount: f32) {
        self.exhaustion = (self.exhaustion + amount).min(40.0);
    }
}

/// A player's experience: `experienceLevel`, `experienceProgress`, `totalExperience` and its
/// score.
#[derive(Clone, Copy, Debug, Default)]
pub struct Experience {
    pub level: i32,
    pub progress: f32,
    pub total: i32,
    pub score: i32,
}

impl Experience {
    /// `getXpNeededForNextLevel`.
    pub fn needed_for_next_level(&self) -> i32 {
        if self.level >= 30 {
            112 + (self.level - 30) * 9
        } else if self.level >= 15 {
            37 + (self.level - 15) * 5
        } else {
            7 + self.level * 2
        }
    }

    /// `giveExperienceLevels`: below nothing it all goes. (The level-up sound has no draw.)
    pub(crate) fn give_levels(&mut self, amount: i32) {
        self.level = self.level.saturating_add(amount);
        if self.level < 0 {
            self.level = 0;
            self.progress = 0.0;
            self.total = 0;
        }
    }

    /// `giveExperiencePoints`.
    pub fn give_points(&mut self, i: i32) {
        self.score = self.score.wrapping_add(i);
        self.progress += i as f32 / self.needed_for_next_level() as f32;
        // `Mth.clamp` of a sum that has already gone round.
        self.total = self.total.wrapping_add(i).max(0);
        while self.progress < 0.0 {
            let remaining = self.progress * self.needed_for_next_level() as f32;
            if self.level > 0 {
                self.give_levels(-1);
                self.progress = 1.0 + remaining / self.needed_for_next_level() as f32;
            } else {
                self.give_levels(-1);
                self.progress = 0.0;
            }
        }
        while self.progress >= 1.0 {
            self.progress = (self.progress - 1.0) * self.needed_for_next_level() as f32;
            self.give_levels(1);
            self.progress /= self.needed_for_next_level() as f32;
        }
    }
}

/// `Inventory.EQUIPMENT_SLOT_MAPPING`: the slots past the 36.
fn equipment_slot(slot: usize) -> Option<Slot> {
    match slot {
        36 => Some(Slot::Feet),
        37 => Some(Slot::Legs),
        38 => Some(Slot::Chest),
        39 => Some(Slot::Head),
        40 => Some(Slot::OffHand),
        41 => Some(Slot::Body),
        42 => Some(Slot::Saddle),
        _ => None,
    }
}

/// `ItemStack.isSameItemSameComponents`.
pub(crate) fn same_item_same_components(a: &Stack, b: &Stack) -> bool {
    a.item == b.item && crate::mob::equipment::components(a) == crate::mob::equipment::components(b)
}

impl Sim {
    /// `Inventory.getItem(slot)` of player `i`: the selected slot is the main hand.
    pub(crate) fn inv_get(&self, i: usize, slot: usize) -> Option<Stack> {
        let l = self.living(i);
        let p = l.player.as_ref()?;
        if slot == p.inventory.selected {
            return l.item(Slot::MainHand).cloned();
        }
        match equipment_slot(slot) {
            Some(s) => l.item(s).cloned(),
            None => p.inventory.items.get(slot).cloned().flatten(),
        }
        .filter(|s| s.count > 0)
    }

    /// `Inventory.setItem(slot, stack)` of player `i`.
    pub(crate) fn inv_set(&mut self, i: usize, slot: usize, st: Option<Stack>) {
        let st = st.filter(|s| s.count > 0);
        let selected = self.living(i).player.as_ref().map_or(0, |p| p.inventory.selected);
        let l = self.living_mut(i);
        if slot == selected {
            l.equipment[Slot::MainHand as usize] = st;
            return;
        }
        match equipment_slot(slot) {
            Some(s) => l.equipment[s as usize] = st,
            None => {
                if let Some(p) = l.player.as_mut()
                    && slot < p.inventory.items.len()
                {
                    p.inventory.items[slot] = st;
                }
            }
        }
    }

    /// The 36 slots and then 36 to 42, as `Inventory.getItem` gives them, of player `uid`.
    pub fn player_inventory(&self, uid: u64) -> Vec<Option<Stack>> {
        let Some(i) = self.index_of(uid).filter(|&i| self.is_player(i)) else { return Vec::new() };
        (0..43).map(|s| self.inv_get(i, s)).collect()
    }

    /// Puts `st` in slot `slot` (0 to 42) of player `uid`'s inventory.
    pub fn set_player_inventory_slot(&mut self, uid: u64, slot: usize, st: Option<Stack>) -> bool {
        let Some(i) = self.index_of(uid).filter(|&i| self.is_player(i)) else { return false };
        if slot > 42 {
            return false;
        }
        self.inv_set(i, slot, st);
        true
    }

    /// Player `uid`'s food data and experience.
    pub fn player_food(&self, uid: u64) -> Option<FoodData> {
        self.living_by_id(uid)?.player.as_ref().map(|p| p.food)
    }

    pub fn player_experience(&self, uid: u64) -> Option<Experience> {
        self.living_by_id(uid)?.player.as_ref().map(|p| p.experience)
    }

    /// Sets player `uid`'s food data, as `/data` would.
    pub fn set_player_food(&mut self, uid: u64, food: FoodData) -> bool {
        let Some(p) = self.living_by_id_mut(uid).and_then(|l| l.player.as_mut()) else { return false };
        p.food = food;
        true
    }

    /// `Container.getMaxStackSize(stack)`: the stack's, and at most 99.
    fn inv_max_stack(st: &Stack) -> u32 {
        st.max.min(99)
    }

    /// `ItemStack.isStackable`.
    pub(crate) fn stackable(&self, st: &Stack) -> bool {
        st.max > 1 && !(crate::mob::equipment::damageable(self, st) && self.damage_value(st) > 0)
    }

    /// `hasRemainingSpaceForItem`.
    fn inv_has_room_for(&self, slot: &Option<Stack>, new: &Stack) -> bool {
        slot.as_ref().is_some_and(|s| {
            same_item_same_components(s, new) && self.stackable(s) && s.count < Self::inv_max_stack(s)
        })
    }

    /// `getSlotWithRemainingSpace`: the selected slot, the off hand, then the 36 in order.
    pub(crate) fn inv_slot_with_room(&self, i: usize, new: &Stack) -> Option<usize> {
        let selected = self.living(i).player.as_ref().map_or(0, |p| p.inventory.selected);
        if self.inv_has_room_for(&self.inv_get(i, selected), new) {
            return Some(selected);
        }
        if self.inv_has_room_for(&self.inv_get(i, 40), new) {
            return Some(40);
        }
        (0..36).find(|&s| self.inv_has_room_for(&self.inv_get(i, s), new))
    }

    /// `getFreeSlot`: the first empty of the 36.
    pub(crate) fn inv_free_slot(&self, i: usize) -> Option<usize> {
        (0..36).find(|&s| self.inv_get(i, s).is_none())
    }

    /// `addResource(slot, stack)`: what does not fit.
    pub(crate) fn inv_add_resource_at(&mut self, i: usize, slot: usize, st: &Stack) -> u32 {
        let mut count = st.count;
        let mut there = self.inv_get(i, slot).unwrap_or_else(|| Stack { count: 0, ..st.clone() });
        let room = Self::inv_max_stack(&there).saturating_sub(there.count);
        let add = count.min(room);
        if add == 0 {
            // An empty slot was filled with nothing: it stays empty.
            return count;
        }
        count -= add;
        there.count += add;
        self.inv_set(i, slot, Some(there));
        count
    }

    /// `addResource(stack)`: a slot with room, else a free one.
    fn inv_add_resource(&mut self, i: usize, st: &Stack) -> u32 {
        match self.inv_slot_with_room(i, st).or_else(|| self.inv_free_slot(i)) {
            Some(slot) => self.inv_add_resource_at(i, slot, st),
            None => st.count,
        }
    }

    /// `Inventory.add(stack)` of player `i`: a damaged item goes whole into a free slot; any
    /// other fills slots with room, then free ones, as long as some goes in. What went in leaves
    /// `st`; a creative player takes all. Whether any went in.
    pub(crate) fn inventory_add(&mut self, i: usize, st: &mut Stack) -> bool {
        if st.count == 0 || st.item == "minecraft:air" {
            return false;
        }
        let creative = self.is_creative(i);
        let damaged = crate::mob::equipment::damageable(self, st) && self.damage_value(st) > 0;
        if damaged {
            if let Some(slot) = self.inv_free_slot(i) {
                self.inv_set(i, slot, Some(st.clone()));
                st.count = 0;
                return true;
            }
            if creative {
                st.count = 0;
                return true;
            }
            return false;
        }
        let mut last;
        loop {
            last = st.count;
            st.count = self.inv_add_resource(i, st);
            if st.count == 0 || st.count >= last {
                break;
            }
        }
        if st.count == last && creative {
            st.count = 0;
            return true;
        }
        st.count < last
    }

    /// `FoodData.eat` of player `i`.
    pub(crate) fn player_eat(&mut self, i: usize, food: i32, saturation_modifier: f32) {
        if let Some(p) = self.living_mut(i).player.as_mut() {
            p.food.eat(food, saturation_modifier);
        }
    }

    /// `Player.causeFoodExhaustion`: none for an invulnerable (creative) player.
    pub(crate) fn player_exhaust(&mut self, i: usize, amount: f32) {
        if self.is_creative(i) {
            return;
        }
        if let Some(p) = self.living_mut(i).player.as_mut() {
            p.food.add_exhaustion(amount);
        }
    }

    /// `DamageSource.getFoodExhaustion`: the damage type's `exhaustion`.
    pub(crate) fn damage_exhaustion(&self, kind: &str) -> f32 {
        self.p.data.damage_types.get(kind).and_then(|t| t.get("exhaustion")).and_then(|v| v.as_f64()).unwrap_or(0.0)
            as f32
    }

    /// `ServerPlayer.tickRegeneration`, at the start of `Player.aiStep`: on peaceful with
    /// natural regeneration, a heart and a point of saturation every second, and food every
    /// half second it is wanted.
    pub(crate) fn player_tick_regeneration(&mut self, i: usize) {
        if self.difficulty_id() != 0 || !self.rules.natural_health_regeneration {
            return;
        }
        let ticks = self.entities[i].ticks;
        if ticks % 20 == 0 {
            let l = self.living(i);
            if l.health < l.max_health() {
                self.living_heal(i, 1.0);
            }
            if let Some(p) = self.living_mut(i).player.as_mut()
                && p.food.saturation < 20.0
            {
                p.food.saturation += 1.0;
            }
        }
        if ticks % 10 == 0
            && let Some(p) = self.living_mut(i).player.as_mut()
            && p.food.food_level < 20
        {
            p.food.food_level += 1;
        }
    }

    /// `FoodData.tick`, after `Player.tick` in `ServerPlayer.doTick`: exhaustion wears
    /// saturation then food; a hurt player heals from saturation when full, slowly when well
    /// fed, and starves at nothing.
    pub(crate) fn player_food_tick(&mut self, i: usize) {
        let peaceful = self.difficulty_id() == 0;
        let hard = self.difficulty_id() == 3;
        let normal = self.difficulty_id() == 2;
        let regen = self.rules.natural_health_regeneration;
        let Some(mut f) = self.living(i).player.as_ref().map(|p| p.food) else { return };
        if f.exhaustion > 4.0 {
            f.exhaustion -= 4.0;
            if f.saturation > 0.0 {
                f.saturation = (f.saturation - 1.0).max(0.0);
            } else if !peaceful {
                f.food_level = (f.food_level - 1).max(0);
            }
        }
        let hurt = {
            let l = self.living(i);
            l.health > 0.0 && l.health < l.max_health()
        };
        let mut heal = 0.0;
        let mut starve = false;
        if regen && f.saturation > 0.0 && hurt && f.food_level >= 20 {
            f.tick_timer += 1;
            if f.tick_timer >= 10 {
                let spent = f.saturation.min(6.0);
                heal = spent / 6.0;
                f.add_exhaustion(spent);
                f.tick_timer = 0;
            }
        } else if regen && f.food_level >= 18 && hurt {
            f.tick_timer += 1;
            if f.tick_timer >= 80 {
                heal = 1.0;
                f.add_exhaustion(6.0);
                f.tick_timer = 0;
            }
        } else if f.food_level <= 0 {
            f.tick_timer += 1;
            if f.tick_timer >= 80 {
                let h = self.living(i).health;
                starve = h > 10.0 || hard || h > 1.0 && normal;
                f.tick_timer = 0;
            }
        } else {
            f.tick_timer = 0;
        }
        // The heal comes before the exhaustion it costs is kept, as `heal` then `addExhaustion`.
        if heal > 0.0 {
            self.living_heal(i, heal);
        }
        if let Some(p) = self.living_mut(i).player.as_mut() {
            p.food = f;
        }
        if starve {
            let src = DamageSource::of("minecraft:starve");
            self.living_hurt(i, &src, 1.0);
        }
    }

    /// The end of `Player.aiStep`: a living, non-spectator player touches what is near it
    /// (`touch`, which is `playerTouch`), and one experience orb among those near, drawn from
    /// its generator.
    pub(crate) fn player_touch_around(&mut self, i: usize) {
        if self.living(i).health <= 0.0 || self.is_spectator(i) {
            return;
        }
        let uid = self.entities[i].uid;
        let me = self.entities[i].aabb();
        let area = match self.entities[i].vehicle.and_then(|v| self.index_of(v)).filter(|&v| self.entities[v].alive) {
            Some(v) => {
                let b = self.entities[v].aabb();
                let m = [me[0].min(b[0]), me[1].min(b[1]), me[2].min(b[2]), me[3].max(b[3]), me[4].max(b[4]), me[5].max(b[5])];
                [m[0] - 1.0, m[1], m[2] - 1.0, m[3] + 1.0, m[4], m[5] + 1.0]
            }
            None => [me[0] - 1.0, me[1] - 0.5, me[2] - 1.0, me[3] + 1.0, me[4] + 0.5, me[5] + 1.0],
        };
        let near: Vec<u64> = self
            .entities_in(&area, |e| e.uid != uid)
            .into_iter()
            .map(|j| self.entities[j].uid)
            .collect();
        let mut orbs = Vec::new();
        for u in near {
            let Some(j) = self.index_of(u) else { continue };
            if matches!(self.entities[j].kind, EntityKind::ExperienceOrb { .. }) {
                orbs.push(u);
            } else if self.entities[j].alive {
                self.player_touch(i, j);
                if self.index_of(uid).is_none_or(|k| !self.is_living(k)) {
                    return;
                }
            }
        }
        if !orbs.is_empty() {
            // RANDOM: `Util.getRandom(orbs, this.random)`.
            let n = self.entities[i].random.next_int(orbs.len() as i32) as usize;
            if let Some(j) = self.index_of(orbs[n]) {
                self.orb_player_touch(j, i);
            }
        }
    }

    /// `Entity.playerTouch` of entity `j` by player `i`, for the types that do anything.
    fn player_touch(&mut self, i: usize, j: usize) {
        match &self.entities[j].kind {
            EntityKind::Item { .. } => self.item_player_touch(j, i),
            EntityKind::Arrow { .. } => self.arrow_player_touch(j, i),
            EntityKind::Living(l) => match l.id.as_str() {
                "minecraft:slime" | "minecraft:magma_cube" | "minecraft:sulfur_cube" => self.cube_player_touch(j, i),
                "minecraft:pufferfish" => {
                    let (f, p) = (self.entities[j].uid, self.entities[i].uid);
                    self.pufferfish_touch_player(f, p);
                }
                _ => {}
            },
            _ => {}
        }
    }

    /// `ItemEntity.playerTouch`: with no pickup delay left, what fits goes into the inventory;
    /// an emptied item entity is gone.
    fn item_player_touch(&mut self, j: usize, i: usize) {
        let EntityKind::Item { stack, pickup_delay, .. } = &self.entities[j].kind else { return };
        let mine = self.entities[j].target.is_none_or(|u| u == self.entities[i].uid);
        if *pickup_delay != 0 || !mine {
            return;
        }
        let mut st = stack.clone();
        let (item, count) = (st.item.clone(), st.count);
        let added = self.inventory_add(i, &mut st);
        // `Inventory.add` works on the entity's own stack, and is false when only a part fitted.
        if let EntityKind::Item { stack, .. } = &mut self.entities[j].kind {
            stack.count = st.count;
        }
        if added && st.count == 0 {
            self.entities[j].alive = false;
        }
        if added {
            self.award_stat(i, "picked_up", &item, count as i32);
        }
    }

    /// `AbstractArrow.playerTouch`: an arrow in the ground (or passing through blocks) and done
    /// shaking is picked up as its `pickup` allows (`tryPickup`); a trident only by its owner or
    /// when it has none, and a returning one by its owner whatever its `pickup`.
    fn arrow_player_touch(&mut self, j: usize, i: usize) {
        let EntityKind::Arrow { in_ground, shake, pickup, stack, trident, .. } = &self.entities[j].kind else { return };
        let (in_ground, shake, pickup, stack, is_trident) = (*in_ground, *shake, *pickup, stack.clone(), trident.is_some());
        let player = self.entities[i].uid;
        let owner = self.entities[j].owner;
        let owned = owner == Some(player);
        if is_trident && !(owned || owner.is_none()) {
            return;
        }
        let no_physics = self.entities[j].no_physics;
        if !(in_ground || no_physics) || shake > 0 {
            return;
        }
        let mut picked = match pickup {
            crate::projectile::Pickup::Disallowed => false,
            crate::projectile::Pickup::Allowed => self.inventory_add(i, &mut stack.clone()),
            crate::projectile::Pickup::CreativeOnly => self.is_creative(i),
        };
        if !picked && is_trident && no_physics && owned {
            picked = self.inventory_add(i, &mut stack.clone());
        }
        if picked {
            self.entities[j].alive = false;
        }
    }

    /// `ExperienceOrb.playerTouch`: once the player's `takeXpDelay` is out, it is set to 2, one
    /// of the orb's count is taken, mending repairs with it first, and what is left is the
    /// player's experience.
    pub(crate) fn orb_player_touch(&mut self, j: usize, i: usize) {
        let EntityKind::ExperienceOrb { value, .. } = self.entities[j].kind else { return };
        let Some(p) = self.living_mut(i).player.as_mut() else { return };
        if p.take_xp_delay != 0 {
            return;
        }
        p.take_xp_delay = 2;
        let remaining = self.repair_player_items(i, value);
        if remaining > 0
            && let Some(p) = self.living_mut(i).player.as_mut()
        {
            p.experience.give_points(remaining);
        }
        if let EntityKind::ExperienceOrb { count, .. } = &mut self.entities[j].kind {
            *count -= 1;
            if *count == 0 {
                self.entities[j].alive = false;
            }
        }
    }

    /// `ExperienceOrb.repairPlayerItems`: a damaged item with `repair_with_xp` worn in a slot
    /// its enchantment covers, drawn from the player's generator, is repaired by what the
    /// experience is worth to it (`modifyDurabilityToRepairFromXp`); what that left over goes
    /// round again.
    fn repair_player_items(&mut self, i: usize, amount: i32) -> i32 {
        let mut picks = Vec::new();
        for slot in Slot::ALL {
            let Some(st) = self.living(i).item(slot) else { continue };
            if !(crate::mob::equipment::damageable(self, st) && self.damage_value(st) > 0) {
                continue;
            }
            for (id, _) in crate::enchant::item_enchantments(Some(st)) {
                if !self.ench_effects(&id, "minecraft:repair_with_xp").is_empty() && self.ench_matches_slot(&id, slot) {
                    picks.push(slot);
                }
            }
        }
        if picks.is_empty() {
            return amount;
        }
        // RANDOM: `Util.getRandomSafe(items, source.getRandom())`.
        let n = self.entities[i].random.next_int(picks.len() as i32) as usize;
        let slot = picks[n];
        let mut st = self.living(i).item(slot).cloned().expect("a damaged item");
        let at = self.entities[i].pos;
        let worth = self.ench_repair_from_xp(&st, amount, at);
        let damage = self.damage_value(&st);
        let repair = worth.min(damage);
        self.set_damage_value(&mut st, damage - repair);
        self.living_mut(i).equipment[slot as usize] = Some(st);
        if repair > 0 {
            let remaining = amount - repair * amount / worth;
            if remaining > 0 {
                return self.repair_player_items(i, remaining);
            }
        }
        0
    }
}

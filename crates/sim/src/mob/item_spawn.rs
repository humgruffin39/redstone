//! Mobs made from an item: `EntityType.spawn` with a stack's settings, as a spawn egg does
//! from a dispenser, and `MobBucketItem.spawn`, as a bucket of fish, axolotl, tadpole or
//! sulfur cube lets its mob out.

use super::{MobOptions, SpawnReason};
use crate::Sim;
use crate::living::Slot;
use crate::world::Stack;
use rdk_core::Pos;
use rdk_core::nbt::{Nbt, from_snbt};
use std::collections::HashMap;

/// What the stack does to the mob after `finalizeSpawn` (`EntityType.createDefaultStackConfig`,
/// and for a bucket `Bucketable.loadFromBucketTag`).
#[derive(Clone, Copy, Debug)]
pub(crate) enum FromItem<'a> {
    /// A spawn egg: its components, then its `ENTITY_DATA` loaded into the mob.
    Egg(&'a Stack),
    /// A mob bucket: its components, then its `BUCKET_ENTITY_DATA`.
    Bucket(&'a Stack),
    /// No item: `EntityType.spawn(level, pos, reason)`.
    Nothing,
}

/// A stack's components, by id.
fn components(st: &Stack) -> HashMap<String, Nbt> {
    match st.components.as_deref().and_then(|c| from_snbt(c).ok()) {
        Some(Nbt::Compound(m)) => m.into_iter().collect(),
        _ => HashMap::new(),
    }
}

/// `Component.getString` of a text component: its text and that of its `extra` parts.
fn plain_text(name: &Nbt) -> String {
    match name {
        Nbt::String(s) => s.to_string(),
        Nbt::List(l) => l.iter().map(plain_text).collect(),
        Nbt::Compound(m) => ["text", "extra"].iter().filter_map(|k| m.get(*k)).map(plain_text).collect(),
        _ => String::new(),
    }
}

impl Sim {
    /// `EntityType.spawn(level, config, pos, reason, tryMoveDown, movedUp)` for a mob type made
    /// from an item, as `EntityType.create` does it: the mob is made, raised by
    /// `getYOffset` when `try_move_down`, set at the block's middle facing a yaw from the level's
    /// generator, given `finalizeSpawn`, then what the item sets; it plays its ambient sound.
    /// Returns the mob.
    pub(crate) fn spawn_mob_from_item(
        &mut self,
        type_id: &str,
        pos: Pos,
        reason: SpawnReason,
        try_move_down: bool,
        moved_up: bool,
        from: FromItem,
    ) -> Option<usize> {
        // `this.create(level, reason)`, then `setPos` a block up for its box.
        let start = [pos.x as f64 + 0.5, pos.y as f64 + 1.0, pos.z as f64 + 0.5];
        let opts = MobOptions { reason: None, ..Default::default() };
        let uid = self.summon_mob(type_id, start, &opts)?;
        let g = self.index_of(uid)?;
        let y_off = if try_move_down { self.spawn_y_offset(pos, moved_up, &self.entities[g].aabb()) } else { 0.0 };
        // `snapTo(x + 0.5, y + yOff, z + 0.5, Mth.wrapDegrees(random.nextFloat() * 360.0F), 0.0F)`.
        let at = [pos.x as f64 + 0.5, pos.y as f64 + y_off, pos.z as f64 + 0.5];
        self.set_entity_pos(g, at);
        self.entities[g].old_pos = at;
        // RANDOM: `Mth.wrapDegrees(level.getRandom().nextFloat() * 360.0F)`.
        let yaw = crate::minecart::wrap_degrees(self.random.next_float() * 360.0);
        {
            let l = self.living_mut(g);
            l.y_rot = yaw;
            l.y_rot_o = yaw;
            l.x_rot = 0.0;
            l.y_head_rot = yaw;
            l.y_body_rot = yaw;
        }
        let kind = self.mob_kind(g);
        kind.finalize_spawn(self, g, reason);
        match from {
            FromItem::Egg(st) => {
                self.apply_item_components(g, st);
                // `updateCustomEntityTag`: the egg's `ENTITY_DATA` (no more than its type unless
                // set otherwise) is merged into the mob's saved data, which is loaded again.
                let comps = components(st);
                if let Some(Nbt::Compound(data)) = comps.get("minecraft:entity_data")
                    && data.keys().any(|k| k != "id")
                {
                    let p = self.entities[g].block_pos();
                    self.note(p, "a spawn egg's saved entity data is loaded into its mob; only the type is read");
                }
                let kind = self.mob_kind(g);
                kind.loaded(self, g);
            }
            FromItem::Nothing => {}
            FromItem::Bucket(st) => {
                self.apply_item_components(g, st);
                let data = match components(st).remove("minecraft:bucket_entity_data") {
                    Some(Nbt::Compound(m)) => m.into_iter().collect(),
                    _ => HashMap::new(),
                };
                self.load_default_bucket_data(g, &data);
                let kind = self.mob_kind(g);
                kind.load_from_bucket(self, g, &data);
            }
        }
        // `addFreshEntityWithPassengers`, then `playAmbientSound`.
        let kind = self.mob_kind(g);
        kind.play_ambient_sound(self, g);
        Some(g)
    }

    /// `EntityType.getYOffset`: how far above the block a box dropped from a block up settles,
    /// against what collides in the block (and the one below when `moved_up`).
    pub(crate) fn spawn_y_offset(&self, pos: Pos, moved_up: bool, entity_box: &crate::entity::Aabb) -> f64 {
        let (x, y, z) = (pos.x as f64, pos.y as f64, pos.z as f64);
        let area = [x, if moved_up { y - 1.0 } else { y }, z, x + 1.0, y + 1.0, z + 1.0];
        let ctx = crate::mob::control::empty_ctx();
        let mut boxes = self.colliders(&area, &ctx);
        boxes.extend(self.entity_colliders(None, &area));
        1.0 + crate::entity::collide_axis(1, entity_box, &boxes, if moved_up { -2.0 } else { -1.0 })
    }

    /// `setCustomName`: the mob counts as named, and a vindicator named Johnny is one for good.
    pub(crate) fn mob_set_custom_name(&mut self, i: usize, name: &Nbt) {
        self.mob_mut(i).named = true;
        self.entities[i].rest.insert("CustomName".into(), name.clone());
        if self.living(i).type_id() == "minecraft:vindicator"
            && plain_text(name) == "Johnny"
            && let Some(r) = self.raider_mut(i)
        {
            r.johnny = true;
        }
    }

    /// `Entity.applyComponentsFromItemStack`: the components an entity's type takes from the item
    /// (a mob's variant and its name), by `applyImplicitComponents`. Custom data is noted.
    pub(crate) fn apply_item_components(&mut self, i: usize, st: &Stack) {
        let comps = components(st);
        let mut keys: Vec<&String> = comps.keys().collect();
        keys.sort();
        for key in keys {
            let value = &comps[key];
            if self.is_mob(i) {
                let kind = self.mob_kind(i);
                if kind.apply_item_component(self, i, key, value) {
                    continue;
                }
            }
            let p = self.entities[i].block_pos();
            match key.as_str() {
                "minecraft:custom_name" if self.is_mob(i) => self.mob_set_custom_name(i, value),
                "minecraft:custom_data" => self.note(p, "the item's custom data goes onto the mob; not simulated"),
                k if k.contains('/') => {
                    self.note(p, format!("the item's {k} would set the mob's variant; not copied for this type"))
                }
                _ => {}
            }
        }
    }

    /// `Bucketable.loadDefaultDataFromBucketTag`: the flags and the health a bucket kept.
    fn load_default_bucket_data(&mut self, i: usize, tag: &HashMap<String, Nbt>) {
        let flag = |k: &str| match tag.get(k) {
            Some(Nbt::Byte(b)) => Some(*b != 0),
            _ => None,
        };
        if let Some(v) = flag("NoAI") {
            self.mob_mut(i).no_ai = v;
        }
        if let Some(v) = flag("Silent") {
            self.living_mut(i).silent = v;
        }
        if let Some(v) = flag("NoGravity") {
            self.living_mut(i).no_gravity = v;
        }
        if let Some(v) = flag("Invulnerable") {
            self.living_mut(i).invulnerable = v;
        }
        if flag("PersistenceRequired") == Some(true) {
            self.mob_mut(i).persistent = true;
        }
        if let Some(Nbt::Float(h)) = tag.get("Health") {
            self.living_mut(i).set_health(*h);
        }
    }

    /// `MobBucketItem.checkExtraContent`: the bucket's mob comes out in `pos` (moved down onto
    /// what is there, as a bucket reason) and an `entity_place` game event comes from there.
    pub(crate) fn mob_bucket_spawn(&mut self, st: &Stack, pos: Pos) {
        let type_id = match st.item.as_str() {
            "minecraft:pufferfish_bucket" => "minecraft:pufferfish",
            "minecraft:salmon_bucket" => "minecraft:salmon",
            "minecraft:cod_bucket" => "minecraft:cod",
            "minecraft:tropical_fish_bucket" => "minecraft:tropical_fish",
            "minecraft:axolotl_bucket" => "minecraft:axolotl",
            "minecraft:sulfur_cube_bucket" => "minecraft:sulfur_cube",
            "minecraft:tadpole_bucket" => "minecraft:tadpole",
            _ => return,
        };
        self.spawn_mob_from_item(type_id, pos, SpawnReason::Bucket, true, false, FromItem::Bucket(st));
        let by = self.actor().map(|_| self.actor_source());
        self.game_event_at(crate::vibration::GameEvent::EntityPlace, pos, crate::vibration::Context::of(by, None));
    }

    /// `SpawnEggItem.getType`: the mob a spawn egg makes, from its name.
    pub(crate) fn spawn_egg_type(&self, st: &Stack) -> Option<String> {
        let id = st.item.strip_suffix("_spawn_egg")?;
        let full = id.to_string();
        self.p.data.entities.iter().any(|(e, _)| *e == full).then_some(full)
    }

    /// The slot `getEquipmentSlotForItem` gives an item on entity `i`: its equippable slot when
    /// the entity can use it, else the main hand.
    pub(crate) fn equipment_slot_for_item(&self, i: usize, st: &Stack) -> Slot {
        match crate::mob::equipment::equippable_slot(&st.item) {
            Some(s) if self.living_can_use_slot(i, s) => s,
            _ => Slot::MainHand,
        }
    }
}

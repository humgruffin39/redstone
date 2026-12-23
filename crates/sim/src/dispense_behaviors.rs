//! The dispenser behaviours that act on what is in front (`net.minecraft.core.dispenser`):
//! equipment onto an entity, spawn eggs, armor stands, chests onto donkeys, mules and llamas,
//! glowstone into a respawn anchor, shears, a brush on an armadillo, honeycomb, a water bottle onto
//! dirt, and blocks into a sulfur cube. Also the parts the player's side shares: charging a respawn
//! anchor and waxing with honeycomb.

use crate::Sim;
use crate::dispense::Dispensed;
use crate::entity::{Aabb, EntityKind};
use crate::level::flag;
use crate::living::LivingOptions;
use crate::mob::SpawnReason;
use crate::mob::item_spawn::FromItem;
use crate::vibration::{Context, GameEvent, Source};
use crate::world::Stack;
use rdk_core::data::StateId;
use rdk_core::nbt::{Nbt, from_snbt, path};
use rdk_core::{Dir, Pos};
use serde_json::Value;

/// `new AABB(pos)`: the block's cube.
fn block_box(p: Pos) -> Aabb {
    let (x, y, z) = (p.x as f64, p.y as f64, p.z as f64);
    [x, y, z, x + 1.0, y + 1.0, z + 1.0]
}

/// `Direction.toYRot`: south 0, west 90, north 180, east 270; up and down (`data2d` -1) 270.
pub(crate) fn to_y_rot(d: Dir) -> f32 {
    match d {
        Dir::South => 0.0,
        Dir::West => 90.0,
        Dir::North => 180.0,
        Dir::East | Dir::Up | Dir::Down => 270.0,
    }
}

impl Sim {
    // What the player's side shares.

    /// `RespawnAnchorBlock.charge(source, level, pos, state)`: one more charge, and a
    /// `block_change` game event caused by `source`.
    pub(crate) fn respawn_anchor_charge(&mut self, pos: Pos, s: StateId, source: Option<Source>) {
        let charges = self.p.data.get(s, "charges").and_then(|c| c.parse::<u32>().ok()).unwrap_or(0);
        let n = self.p.data.with(s, "charges", &(charges + 1).to_string());
        self.set_block(pos, n, flag::ALL);
        self.game_event_at(GameEvent::BlockChange, pos, Context::of(source, Some(n)));
    }

    /// `HoneycombItem.getWaxed`: the waxed block of a weathering copper block, with the same
    /// property values.
    pub(crate) fn honeycomb_waxed(&self, s: StateId) -> Option<StateId> {
        if !self.is_weathering_copper(s) {
            return None;
        }
        let name = self.p.info(s).id.trim_start_matches("minecraft:");
        let waxed = self.p.data.block_index(&format!("minecraft:waxed_{name}"))?;
        Some(self.with_properties_of(waxed, s))
    }

    /// `HoneycombItem.useOn` by the player `by`, or by none: the block is waxed, with a `block_change`
    /// game event, and for a double chest one for its other half too. Returns whether it was.
    pub(crate) fn honeycomb_use_on(&mut self, pos: Pos, by: Option<Source>) -> bool {
        let old = self.get(pos);
        let Some(waxed) = self.honeycomb_waxed(old) else { return false };
        self.set_block(pos, waxed, flag::ALL | flag::IMMEDIATE);
        self.game_event_at(GameEvent::BlockChange, pos, Context::of(by, Some(waxed)));
        if self.p.info(old).is_a("ChestBlock") && self.p.data.get(old, "type").is_some_and(|t| t != "single") {
            let other = pos.offset(self.chest_partner_dir(old));
            let s = self.get(other);
            self.game_event_at(GameEvent::BlockChange, other, Context::of(by, Some(s)));
        }
        true
    }

    // Equipment.

    /// `EquipDispenseBehavior`: the first living entity in the block
    /// in front that `canEquipWithDispenser` takes one of the item into its slot; a mob keeps it
    /// for sure and no longer despawns. Returns whether one did.
    pub(crate) fn dispense_equipment(&mut self, front: Pos, st: &mut Stack) -> bool {
        let found = self.entities_in(&block_box(front), |e| matches!(e.kind, EntityKind::Living(_)));
        let Some(t) = found.into_iter().find(|&j| self.can_equip_with_dispenser(j, st)) else { return false };
        let slot = self.equipment_slot_for_item(t, st);
        // `dispensed.split(1)`.
        let one = Stack { count: 1, ..st.clone() };
        st.count -= 1;
        self.living_set_item_slot(t, slot, Some(one));
        if self.is_mob(t) {
            self.mob_set_guaranteed_drop(t, slot);
            self.mob_mut(t).persistent = true;
        }
        true
    }

    /// `EquipSulfurCubeDispenseBehavior`: the first sulfur cube in the block in front that swallows
    /// one of the item. Returns whether one did.
    pub(crate) fn dispense_into_sulfur_cube(&mut self, front: Pos, st: &mut Stack) -> bool {
        if !self.held_tagged(Some(st), "minecraft:sulfur_cube_swallowable") {
            return false;
        }
        let found = self.entities_in(&block_box(front), |e| matches!(e.kind, EntityKind::Living(_)));
        for j in found {
            if self.living(j).id != "minecraft:sulfur_cube" {
                continue;
            }
            if self.sulfur_cube_equip_item(j, st) {
                st.count -= 1;
                return true;
            }
        }
        false
    }

    // Mobs and entities.

    /// `SpawnMobDispenseBehavior`: the mob the stack's `entity_data` names appears in front (moved
    /// down onto what is there unless the dispenser faces up), and an `entity_place` game event comes
    /// from the dispenser. Returns whether it did.
    pub(crate) fn dispense_spawn_egg(&mut self, pos: Pos, facing: Dir, st: &mut Stack) -> bool {
        let Some(type_id) = self.stack_entity_type(st) else { return false };
        let front = pos.offset(facing);
        let made = self.spawn_mob_from_item(
            &type_id,
            front,
            SpawnReason::Dispenser,
            facing != Dir::Up,
            false,
            FromItem::Egg(st),
        );
        if made.is_none() {
            self.note(front, format!("a spawn egg would make {type_id} here, which the simulator cannot summon"));
            return false;
        }
        st.count -= 1;
        self.game_event_at(GameEvent::EntityPlace, pos, Context::default());
        true
    }

    /// `PlaceArmorStandDispenseBehavior`: `EntityTypes.ARMOR_STAND.spawn` at the block in front, its
    /// yaw drawn and then turned the way the dispenser faces.
    pub(crate) fn dispense_armor_stand(&mut self, front: Pos, facing: Dir, st: &mut Stack) {
        let at = [front.x as f64 + 0.5, front.y as f64, front.z as f64 + 0.5];
        let Some(uid) = self.summon_living("minecraft:armor_stand", at, &LivingOptions::default()) else { return };
        let i = self.index_of(uid).expect("the armor stand");
        // RANDOM: `snapTo`'s `Mth.wrapDegrees(level.getRandom().nextFloat() * 360.0F)`.
        let yaw = crate::minecart::wrap_degrees(self.random.next_float() * 360.0);
        let l = self.living_mut(i);
        l.y_rot_o = yaw;
        l.x_rot = 0.0;
        // The config: `setYRot(direction.toYRot())`, then the item's components.
        l.y_rot = to_y_rot(facing);
        self.apply_stack_config(i, st);
        st.count -= 1;
    }

    /// `EquipChestBehavior`: a tamed donkey, mule or llama without a chest in front takes one
    /// (`getSlot(499).set`), which only a chest fits. Returns whether one did.
    pub(crate) fn dispense_chest(&mut self, front: Pos, st: &mut Stack) -> bool {
        if st.item != "minecraft:chest" {
            return false;
        }
        let found = self.entities_in(&block_box(front), |e| matches!(e.kind, EntityKind::Living(_)));
        for j in found {
            let Some((chest, tamed)) = self.chested_horse(j) else { continue };
            if self.is_alive(j) && !chest && tamed {
                let uid = self.entities[j].uid;
                self.horse_set_chest(uid, true);
                // RANDOM: the sound's pitch, `random.nextFloat() - random.nextFloat()`.
                self.random.next_float();
                self.random.next_float();
                st.count -= 1;
                return true;
            }
        }
        false
    }

    /// `ShearDispenseBehavior`: a full beehive in front gives its honeycomb, else the first entity
    /// there that is leashed or holds a leash has it cut, or one that is `Shearable` and ready is
    /// sheared. The shears wear by one when they did something. Returns whether they did.
    pub(crate) fn dispense_shears(&mut self, pos: Pos, front: Pos, st: &mut Stack) -> bool {
        let done = self.try_shear_beehive(front) || self.try_shear_entity(front, st);
        if done {
            self.hurt_and_break_unowned(st, 1, pos);
        }
        done
    }

    /// `ShearDispenseBehavior.tryShearBeehive`: from a hive with honey level 5, the
    /// `harvest/beehive` honeycomb pops out, the honey goes and the bees come out
    /// (`releaseBeesAndResetHoneyLevel`, `BEE_RELEASED`), with a `shear` game event.
    fn try_shear_beehive(&mut self, front: Pos) -> bool {
        let s = self.get(front);
        if !self.p.info(s).has_tag("minecraft:beehives") || !self.p.info(s).is_a("BeehiveBlock") {
            return false;
        }
        let honey = self.p.data.get(s, "honey_level").and_then(|h| h.parse::<u32>().ok());
        if honey.is_none_or(|h| h < 5) {
            return false;
        }
        // `dropHoneycomb`: the `harvest/beehive` table gives three and draws nothing.
        self.pop_resource(front, "minecraft:honeycomb", 3);
        self.set_block(front, self.p.data.with(s, "honey_level", "0"), flag::ALL);
        self.beehive_empty(front, s, None, crate::mob::kinds::BeeRelease::BeeReleased);
        self.game_event_at(GameEvent::Shear, front, Context::default());
        true
    }

    /// `ShearDispenseBehavior.tryShearEntity`.
    fn try_shear_entity(&mut self, front: Pos, tool: &Stack) -> bool {
        let found = self.entities_in(&block_box(front), |_| true);
        for j in found {
            if self.is_spectator(j) {
                continue;
            }
            if self.shear_off_all_leash_connections(j, None) {
                return true;
            }
            if self.entities[j].alive && self.is_mob(j) {
                let kind = self.mob_kind(j);
                if kind.shear(self, j, Some(tool)) {
                    self.game_event_at(GameEvent::Shear, front, Context::default());
                    return true;
                }
            }
        }
        false
    }

    /// `BrushArmadilloDispenseBehavior`: the first armadillo alive in front that a brush takes a scute
    /// off wears the brush by 16. Returns whether one did.
    pub(crate) fn dispense_brush(&mut self, pos: Pos, front: Pos, st: &mut Stack) -> bool {
        let found = self.entities_in(&block_box(front), |e| matches!(&e.kind, EntityKind::Living(l) if l.id == "minecraft:armadillo"));
        for j in found {
            if self.is_alive(j) && self.armadillo_brush_off_scute(j) {
                self.hurt_and_break_unowned(st, 16, pos);
                return true;
            }
        }
        false
    }

    // Blocks.

    /// `ChargeRespawnAnchorDispenseBehavior`: a respawn anchor in front takes one; a full one takes
    /// none, and nothing else happens to the glowstone.
    pub(crate) fn dispense_glowstone(&mut self, front: Pos, st: Stack) -> Dispensed {
        let s = self.get(front);
        if self.p.info(s).id != "minecraft:respawn_anchor" {
            return Dispensed::Failure;
        }
        if self.p.data.get(s, "charges") == Some("4") {
            return Dispensed::Stop;
        }
        self.respawn_anchor_charge(front, s, None);
        Dispensed::Success(Stack { count: st.count - 1, ..st })
    }

    /// `TransformBlockDispenseBehavior`: the behaviour's `BlockTransformer` on the side of the block in
    /// front that faces the dispenser, for no player. Returns whether it made another block.
    pub(crate) fn dispense_transform(&mut self, behavior: &Value, pos: Pos, facing: Dir, st: &mut Stack) -> bool {
        let Some(transforms) = behavior.get("transformer").and_then(|t| self.block_transformer(t)) else { return false };
        self.transform_block(&transforms, pos.offset(facing), facing.opposite(), Some(st))
    }

    /// `ConvertToMudDispenseBehavior`: a water bottle turns a block in `#convertible_to_mud` in front
    /// to mud, splashing from the level's generator, with a `fluid_place` game event from the
    /// dispenser. Returns whether it did.
    pub(crate) fn dispense_potion(&mut self, pos: Pos, front: Pos, st: &Stack) -> bool {
        if !is_water_potion(st) || !self.p.info(self.get(front)).has_tag("minecraft:convertible_to_mud") {
            return false;
        }
        for _ in 0..5 {
            // RANDOM: `pos.getX() + random.nextDouble()` and `pos.getZ() + random.nextDouble()`
            // for each of five splash particles, on `level.getRandom()`.
            self.random.next_double();
            self.random.next_double();
        }
        self.game_event_at(GameEvent::FluidPlace, pos, Context::default());
        let mud = self.p.data.block_index("minecraft:mud").expect("mud");
        self.set_block(front, self.p.default_of(mud), flag::ALL);
        true
    }
}

/// `potion.is(Potions.WATER)`: the stack's potion contents name water, in the long form or the
/// short.
fn is_water_potion(st: &Stack) -> bool {
    let Some(c) = st.components.as_deref().and_then(|c| from_snbt(c).ok()) else { return false };
    match path(&c, &["minecraft:potion_contents"]) {
        Some(Nbt::String(p)) => p == "minecraft:water",
        Some(contents) => matches!(path(contents, &["potion"]), Some(Nbt::String(p)) if p == "minecraft:water"),
        None => false,
    }
}

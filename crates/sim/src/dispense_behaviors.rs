//! The dispenser behaviours that act on what is in front, from `DispenseItemBehavior.bootstrap`
//! and its classes: equipment onto an entity (`EquipmentDispenseItemBehavior`), spawn eggs
//! (`SpawnEggItemBehavior`), armor stands, chests onto donkeys, mules and llamas, glowstone into
//! a respawn anchor, shears (`ShearsDispenseItemBehavior`), a brush on an armadillo, honeycomb,
//! a water bottle onto dirt, and blocks into a sulfur cube
//! (`SulfurCubeBlockDispenseItemBehavior`). Also the parts the player's side shares: charging
//! a respawn anchor and waxing with honeycomb.

use crate::Sim;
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

/// `new AABB(pos)`: the block's cube.
fn block_box(p: Pos) -> Aabb {
    let (x, y, z) = (p.x as f64, p.y as f64, p.z as f64);
    [x, y, z, x + 1.0, y + 1.0, z + 1.0]
}

/// `Direction.toYRot`: south 0, west 90, north 180, east 270; up and down (`data2d` -1) 270.
fn to_y_rot(d: Dir) -> f32 {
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

    /// `EquipmentDispenseItemBehavior.dispenseEquipment`: the first living entity in the block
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

    /// `SulfurCubeBlockDispenseItemBehavior.dispenseBlock`: the first sulfur cube in the block in
    /// front that swallows one of the item. Returns whether one did.
    pub(crate) fn dispense_into_sulfur_cube(&mut self, front: Pos, st: &mut Stack) -> bool {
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

    /// `SpawnEggItemBehavior.execute`: the egg's mob appears in front (moved down onto what is
    /// there unless the dispenser faces up), and an `entity_place` game event comes from the
    /// dispenser. Returns what stays in the slot.
    pub(crate) fn dispense_spawn_egg(&mut self, pos: Pos, facing: Dir, st: Stack) -> Option<Stack> {
        let Some(type_id) = self.spawn_egg_type(&st) else { return Some(st) };
        let front = pos.offset(facing);
        let made = self.spawn_mob_from_item(
            &type_id,
            front,
            SpawnReason::Dispenser,
            facing != Dir::Up,
            false,
            FromItem::Egg(&st),
        );
        if made.is_none() {
            self.note(front, format!("a spawn egg would make {type_id} here, which the simulator cannot summon"));
            return Some(st);
        }
        self.game_event_at(GameEvent::EntityPlace, pos, Context::default());
        Some(Stack { count: st.count - 1, ..st })
    }

    /// The armor stand behaviour: `EntityTypes.ARMOR_STAND.spawn` at the block in front, its yaw
    /// drawn and then turned the way the dispenser faces. Returns what stays in the slot.
    pub(crate) fn dispense_armor_stand(&mut self, pos: Pos, facing: Dir, st: Stack) -> Option<Stack> {
        let front = pos.offset(facing);
        let at = [front.x as f64 + 0.5, front.y as f64, front.z as f64 + 0.5];
        let Some(uid) = self.summon_living("minecraft:armor_stand", at, &LivingOptions::default()) else {
            return Some(st);
        };
        let i = self.index_of(uid).expect("the armor stand");
        // RANDOM: `snapTo`'s `Mth.wrapDegrees(level.getRandom().nextFloat() * 360.0F)`.
        let yaw = crate::minecart::wrap_degrees(self.random.next_float() * 360.0);
        let l = self.living_mut(i);
        l.y_rot_o = yaw;
        l.x_rot = 0.0;
        // The config: `setYRot(direction.toYRot())`, then the item's components.
        l.y_rot = to_y_rot(facing);
        self.apply_item_components(i, &st);
        if st.components.as_deref().is_some_and(|c| c.contains("minecraft:entity_data")) {
            self.note(front, "an armor stand item's saved entity data goes onto the stand; not copied");
        }
        Some(Stack { count: st.count - 1, ..st })
    }

    /// The chest behaviour: a tamed donkey, mule or llama without a chest in front takes one
    /// (`getSlot(499).set`); else it is thrown. Returns what stays in the slot.
    pub(crate) fn dispense_chest(&mut self, pos: Pos, facing: Dir, st: Stack) -> Option<Stack> {
        let front = pos.offset(facing);
        let found = self.entities_in(&block_box(front), |e| matches!(e.kind, EntityKind::Living(_)));
        for j in found {
            let Some((chest, tamed)) = self.chested_horse(j) else { continue };
            if !self.is_alive(j) || chest {
                continue;
            }
            if tamed {
                let uid = self.entities[j].uid;
                self.horse_set_chest(uid, true);
                return Some(Stack { count: st.count - 1, ..st });
            }
        }
        self.dispense_thrown(pos, st)
    }

    /// The shears behaviour: a full beehive in front gives its honeycomb, else the first entity
    /// there that is leashed or holds a leash has it cut, or one that is `Shearable` and ready is
    /// sheared. The shears wear by one when they did something. Returns what stays in the slot.
    pub(crate) fn dispense_shears(&mut self, pos: Pos, facing: Dir, mut st: Stack) -> Option<Stack> {
        let front = pos.offset(facing);
        if self.try_shear_beehive(front) || self.try_shear_entity(front, &st) {
            self.hurt_and_break_unowned(&mut st, 1, pos);
        }
        Some(st)
    }

    /// `ShearsDispenseItemBehavior.tryShearBeehive`: from a hive with honey level 5, the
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

    /// `ShearsDispenseItemBehavior.tryShearEntity`.
    fn try_shear_entity(&mut self, front: Pos, tool: &Stack) -> bool {
        let found = self.entities_in(&block_box(front), |_| true);
        for j in found {
            if self.is_spectator(j) {
                continue;
            }
            if self.shear_off_all_leash_connections(j) {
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

    /// `Entity.shearOffAllLeashConnections(null)`: the leashes of the mobs leashed to entity `j`
    /// (within the 32-block box around it) and its own are dropped, each leaving a lead; then a
    /// `shear` game event from where it is. Returns whether any was.
    pub(crate) fn shear_off_all_leash_connections(&mut self, j: usize) -> bool {
        let uid = self.entities[j].uid;
        let b = self.entities[j].aabb();
        let c = [(b[0] + b[3]) / 2.0, (b[1] + b[4]) / 2.0, (b[2] + b[5]) / 2.0];
        let area = [c[0] - 16.0, c[1] - 16.0, c[2] - 16.0, c[0] + 16.0, c[1] + 16.0, c[2] + 16.0];
        let leashed: Vec<usize> = self
            .entities_in(&area, |_| true)
            .into_iter()
            .filter(|&k| self.is_mob(k) && self.mob(k).leash_holder == Some(uid))
            .collect();
        let mut dropped = !leashed.is_empty();
        if self.is_mob(j) && self.mob(j).leash_holder.is_some() {
            self.drop_leash(j);
            dropped = true;
        }
        for k in leashed {
            self.drop_leash(k);
        }
        if dropped {
            let at = self.entities[j].pos;
            self.game_event(GameEvent::Shear, at, Context::default());
        }
        dropped
    }

    /// `Leashable.dropLeash()`: off its holder, which `Mob.onLeashRemoved` follows by
    /// forgetting its home; a lead drops where it is; a knot holding no other leash goes
    /// (`LeashFenceKnotEntity.notifyLeasheeRemoved`).
    pub(crate) fn drop_leash(&mut self, k: usize) {
        let Some(holder) = self.mob_mut(k).leash_holder.take() else { return };
        self.mob_mut(k).clear_home();
        let at = self.entities[k].pos;
        let lead = self.stack_of("minecraft:lead");
        self.spawn_item(at, lead, 10);
        let Some(h) = self.index_of(holder) else { return };
        let knot = matches!(&self.entities[h].kind, EntityKind::Attached(a) if a.kind == crate::attached::AttachedKind::LeashKnot);
        if knot {
            let b = self.entities[h].aabb();
            let c = [(b[0] + b[3]) / 2.0, (b[1] + b[4]) / 2.0, (b[2] + b[5]) / 2.0];
            let area = [c[0] - 16.0, c[1] - 16.0, c[2] - 16.0, c[0] + 16.0, c[1] + 16.0, c[2] + 16.0];
            let still = self
                .entities_in(&area, |_| true)
                .into_iter()
                .any(|m| self.is_mob(m) && self.mob(m).leash_holder == Some(holder));
            if !still {
                self.remove_entity(h);
            }
        }
    }

    /// The brush behaviour: the first armadillo in front (not a spectator) that a brush takes a
    /// scute off wears the brush by 16. Returns what stays in the slot.
    pub(crate) fn dispense_brush(&mut self, pos: Pos, facing: Dir, mut st: Stack) -> Option<Stack> {
        let front = pos.offset(facing);
        let found = self.entities_in(&block_box(front), |e| matches!(e.kind, EntityKind::Living(_)));
        for j in found {
            if self.living(j).id != "minecraft:armadillo" || self.is_spectator(j) {
                continue;
            }
            if self.armadillo_brush_off_scute(j) {
                self.hurt_and_break_unowned(&mut st, 16, pos);
                return Some(st);
            }
        }
        Some(st)
    }

    // Blocks.

    /// The glowstone behaviour: a respawn anchor in front not fully charged takes one; a full
    /// one takes none; anything else and it is thrown. Returns what stays in the slot.
    pub(crate) fn dispense_glowstone(&mut self, pos: Pos, facing: Dir, st: Stack) -> Option<Stack> {
        let front = pos.offset(facing);
        let s = self.get(front);
        if self.p.info(s).id != "minecraft:respawn_anchor" {
            return self.dispense_thrown(pos, st);
        }
        if self.p.data.get(s, "charges") == Some("4") {
            return Some(st);
        }
        self.respawn_anchor_charge(front, s, None);
        Some(Stack { count: st.count - 1, ..st })
    }

    /// The honeycomb behaviour: a weathering copper block in front is waxed (with no game
    /// event, unlike the player's); anything else and it is thrown. Returns what stays.
    pub(crate) fn dispense_honeycomb(&mut self, pos: Pos, facing: Dir, st: Stack) -> Option<Stack> {
        let front = pos.offset(facing);
        let Some(waxed) = self.honeycomb_waxed(self.get(front)) else { return self.dispense_thrown(pos, st) };
        self.set_block(front, waxed, flag::ALL);
        Some(Stack { count: st.count - 1, ..st })
    }

    /// The potion behaviour: a water bottle turns a block in `#convertible_to_mud` in front to
    /// mud, splashing from the level's generator, with a `fluid_place` game event from the
    /// dispenser, and leaves a glass bottle; any other potion, or another block, and it is
    /// thrown. Returns what stays in the slot.
    pub(crate) fn dispense_potion(&mut self, pos: Pos, facing: Dir, slot: usize, st: Stack) -> Option<Stack> {
        let front = pos.offset(facing);
        if !is_water_potion(&st) || !self.p.info(self.get(front)).has_tag("minecraft:convertible_to_mud") {
            return self.dispense_thrown(pos, st);
        }
        for _ in 0..5 {
            // RANDOM: `pos.getX() + random.nextDouble()` and `pos.getZ() + random.nextDouble()`
            // for each of five splash particles, on `level.getRandom()`.
            self.random.next_double();
            self.random.next_double();
        }
        self.game_event_at(GameEvent::FluidPlace, pos, Context::default());
        let mud = self.p.data.block_index("minecraft:mud").expect("mud");
        self.set_block(front, self.p.data.blocks[mud as usize].default_state, flag::ALL);
        self.dispense_consume_with_remainder(pos, slot, st, "minecraft:glass_bottle")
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

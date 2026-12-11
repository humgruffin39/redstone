//! What a player's held item does to the block it is used on: each class's `useItemOn`, which
//! `ServerPlayerGameMode.useItemOn` runs before `useWithoutItem`. The player's inventory is not
//! simulated: the item is not used up, and what the player would take back is left out.

use crate::Sim;
use crate::blocks::P;
use crate::level::flag;
use crate::placing::{Click, Ctx};
use crate::world::Stack;
use rdk_core::data::StateId;
use rdk_core::nbt::{Nbt, to_snbt};
use rdk_core::{Dir, Pos};

/// What a `useItemOn` gives back.
pub(crate) enum ItemUse {
    /// The click stops here: true when it counts as used (`consumesAction`), false for `PASS`,
    /// after which only the item's own `useOn` would run.
    Done(bool),
    /// `TRY_WITH_EMPTY_HAND`: go on to `useWithoutItem`.
    TryEmptyHand,
}

/// Which `CauldronInteraction.Dispatcher` a cauldron uses.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cauldron {
    Empty,
    Water,
    Lava,
    PowderSnow,
}

/// Whether the hand holds `item`.
fn is(held: Option<&Stack>, item: &str) -> bool {
    held.is_some_and(|h| h.item == item)
}

/// The component `key` of the held stack, read from its text form.
fn component(held: Option<&Stack>, key: &str) -> Option<Nbt> {
    let text = held?.components.as_deref()?;
    match rdk_core::nbt::from_snbt(text).ok()? {
        Nbt::Compound(mut m) => m.remove(key),
        _ => None,
    }
}

/// `PotionContents.is(Potions.WATER)` for a potion's `potion_contents`, written as the potion's id
/// or as `{potion: id}`.
fn water_potion(held: Option<&Stack>) -> bool {
    let id = match component(held, "minecraft:potion_contents") {
        Some(Nbt::String(s)) => s,
        Some(Nbt::Compound(m)) => match m.get("potion") {
            Some(Nbt::String(s)) => s.clone(),
            _ => return false,
        },
        _ => return false,
    };
    id == "minecraft:water" || id == "water"
}

impl Sim {
    /// A full stack of `item` with its default components, as the bench player holds it.
    pub fn held(&self, item: &str) -> Stack {
        let item = if item.contains(':') { item.to_string() } else { format!("minecraft:{item}") };
        let max = self.p.data.item(&item).map_or(64, |i| i.max_stack);
        Stack { item, count: max, max, components: None }
    }

    /// Whether the held item has the item tag `tag`.
    pub(crate) fn held_tagged(&self, held: Option<&Stack>, tag: &str) -> bool {
        held.and_then(|h| self.p.data.item(&h.item)).is_some_and(|i| i.has_tag(tag))
    }

    /// The block the held item places, if it is a `BlockItem`.
    fn held_block(&self, held: Option<&Stack>) -> Option<u32> {
        let i = self.p.data.item(&held?.item)?;
        self.p.data.block_index(i.block.as_deref()?)
    }

    /// `useItemOn`, by the class whose version the block runs. `held` is `None` for an empty hand;
    /// `face` and `hit` are the face and point clicked, and `facing` the way the player looks.
    pub(crate) fn item_use(
        &mut self,
        pos: Pos,
        s: StateId,
        held: Option<&Stack>,
        face: Dir,
        hit: [f64; 3],
        facing: Dir,
    ) -> ItemUse {
        let info = self.p.info(s);
        let lit = self.p.data.get(s, "lit") == Some("true");
        let Some(class) = info.declarer("useItemOn") else { return ItemUse::TryEmptyHand };
        match class {
            "AbstractCauldronBlock" => self.cauldron_use(pos, s, held),
            "BeehiveBlock" => self.beehive_use(pos, s, held),
            "CakeBlock" => self.cake_use(pos, s, held),
            "CampfireBlock" => self.campfire_use(pos, s, held),
            // `CandleBlock.useItemOn`: an empty hand puts lit candles out (a survival player may build).
            "CandleBlock" if held.is_none() && lit => {
                self.extinguish(pos, s);
                ItemUse::Done(true)
            }
            "CandleBlock" => ItemUse::TryEmptyHand,
            // `CandleCakeBlock.useItemOn`: flint and steel and fire charges light the candle by their
            // own `useOn`; an empty hand on the upper half puts the candle out.
            "CandleCakeBlock" => {
                if is(held, "minecraft:flint_and_steel") || is(held, "minecraft:fire_charge") {
                    ItemUse::Done(false)
                } else if hit[1] - pos.y as f64 > 0.5 && held.is_none() && lit {
                    self.extinguish(pos, s);
                    ItemUse::Done(true)
                } else {
                    ItemUse::TryEmptyHand
                }
            }
            "CeilingHangingSignBlock" | "WallHangingSignBlock" => {
                // `shouldTryToChainAnotherHangingSign`: a hanging sign held under a ceiling sign, or
                // against a wall sign's edge, is placed by its item instead.
                let hanging = self.held_block(held).is_some_and(|b| {
                    self.p.info(self.p.default_of(b)).is_a("CeilingHangingSignBlock")
                });
                let edge = if class == "CeilingHangingSignBlock" {
                    face == Dir::Down
                } else {
                    face.axis() != self.p.dir(s, P::Facing).axis()
                };
                if self.bes.get(pos).is_some() && !self.sign_runs_commands(pos, s, hit, facing) && hanging && edge {
                    ItemUse::Done(false)
                } else {
                    self.sign_use(pos, s, held, hit, facing)
                }
            }
            "SignBlock" => self.sign_use(pos, s, held, hit, facing),
            "ChiseledBookShelfBlock" => self.add_book(pos, s, held, face, hit),
            "ComposterBlock" => {
                let level = self.p.index(s, P::Level);
                let compostable = held.and_then(|h| self.p.data.item(&h.item)).is_some_and(|i| i.compost.is_some());
                if level < 8 && compostable {
                    if level < 7 {
                        let item = held.map(|h| h.item.clone()).unwrap_or_default();
                        self.composter_add_layer(pos, &item);
                    }
                    ItemUse::Done(true)
                } else {
                    ItemUse::TryEmptyHand
                }
            }
            "CopperGolemStatueBlock" => {
                if self.held_tagged(held, "minecraft:axes") {
                    // The axe's own `useOn` scrapes off the wax.
                    ItemUse::Done(false)
                } else {
                    self.statue_next_pose(pos, s);
                    ItemUse::Done(true)
                }
            }
            "WeatheringCopperGolemStatueBlock" => self.weathering_statue_use(pos, s, held),
            "DecoratedPotBlock" => self.pot_insert(pos, s, held),
            "FlowerPotBlock" => self.pot_plant(pos, s, held),
            "JukeboxBlock" => self.insert_record(pos, s, held),
            "LecternBlock" => self.lectern_use(pos, s, held),
            // `NoteBlock.useItemOn`: a head held over the top is placed on it by its item.
            "NoteBlock" => {
                if self.held_tagged(held, "minecraft:noteblock_top_instruments") && face == Dir::Up {
                    ItemUse::Done(false)
                } else {
                    ItemUse::TryEmptyHand
                }
            }
            "PumpkinBlock" => self.carve_pumpkin(pos, held, face, facing),
            // `RedStoneOreBlock.useItemOn`: `interact` lights it; a block item that can be placed
            // against it goes on to be placed.
            "RedStoneOreBlock" => {
                if !lit {
                    self.set_block(pos, self.p.data.with(s, "lit", "true"), flag::ALL);
                }
                let places = self.held_block(held).is_some() && self.can_place_against(pos, held, face, hit, facing);
                ItemUse::Done(!places)
            }
            // `RespawnAnchorBlock.useItemOn`: glowstone charges it. The off hand is always empty.
            "RespawnAnchorBlock" => {
                let charges = self.p.data.get(s, "charges").and_then(|c| c.parse::<u32>().ok()).unwrap_or(0);
                if is(held, "minecraft:glowstone") && charges < 4 {
                    // `charge`.
                    let n = self.p.data.with(s, "charges", &(charges + 1).to_string());
                    self.set_block(pos, n, flag::ALL);
                    ItemUse::Done(true)
                } else {
                    ItemUse::TryEmptyHand
                }
            }
            "ShelfBlock" => self.shelf_use(pos, s, held, face, hit),
            // `SweetBerryBushBlock.useItemOn`: bone meal on a bush not yet grown is the item's own
            // `useOn`.
            "SweetBerryBushBlock" => {
                let age = self.p.data.get(s, "age").and_then(|a| a.parse::<i32>().ok()).unwrap_or(0);
                if age != 3 && is(held, "minecraft:bone_meal") {
                    ItemUse::Done(false)
                } else {
                    ItemUse::TryEmptyHand
                }
            }
            "TntBlock" => {
                if !is(held, "minecraft:flint_and_steel") && !is(held, "minecraft:fire_charge") {
                    return ItemUse::TryEmptyHand;
                }
                if self.prime_tnt(pos, true) {
                    self.set_block(pos, self.air(), flag::ALL | flag::IMMEDIATE);
                } else if !self.tnt_explodes() {
                    return ItemUse::Done(false);
                }
                ItemUse::Done(true)
            }
            // `VaultBlock.useItemOn`: a key held to an active vault.
            "VaultBlock" => {
                if held.is_some() && self.p.data.get(s, "vault_state") == Some("active") {
                    if self.bes.get(pos).is_none() {
                        return ItemUse::TryEmptyHand;
                    }
                    self.note(pos, "a key unlocks a vault and draws its loot, which is not simulated");
                    ItemUse::Done(true)
                } else {
                    ItemUse::TryEmptyHand
                }
            }
            _ => ItemUse::TryEmptyHand,
        }
    }

    // Cauldrons.

    /// `AbstractCauldronBlock.useItemOn`: the `CauldronInteraction` the cauldron's dispatcher in
    /// `CauldronInteractions` has for the item, its tags first.
    fn cauldron_use(&mut self, pos: Pos, s: StateId, held: Option<&Stack>) -> ItemUse {
        let Some(h) = held else { return ItemUse::TryEmptyHand };
        let kind = match self.p.info(s).id.as_str() {
            "minecraft:cauldron" => Cauldron::Empty,
            "minecraft:water_cauldron" => Cauldron::Water,
            "minecraft:lava_cauldron" => Cauldron::Lava,
            "minecraft:powder_snow_cauldron" => Cauldron::PowderSnow,
            _ => return ItemUse::TryEmptyHand,
        };
        let level = self.p.data.get(s, "level").and_then(|l| l.parse::<u32>().ok()).unwrap_or(0);
        let full = |id: &str| self.p.data.block_index(id).map(|b| self.p.data.with(self.p.default_of(b), "level", "3"));
        let plain = |id: &str| self.p.data.block_index(id).map(|b| self.p.default_of(b));
        // `isUnderWater`.
        let under_water = self.fluid_at(pos.above()).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water);
        if kind == Cauldron::Water && self.held_tagged(held, "minecraft:cauldron_can_remove_dye") {
            // `dyedItemIteration`.
            if component(held, "minecraft:dyed_color").is_none() {
                return ItemUse::TryEmptyHand;
            }
            self.lower_fill_level(pos, s);
            return ItemUse::Done(true);
        }
        let item_block = self.held_block(held).map(|b| self.p.info(self.p.default_of(b)));
        let banner = item_block.is_some_and(|b| b.is_a("BannerBlock"));
        let dyed_box = item_block.is_some_and(|b| b.is_a("ShulkerBoxBlock") && b.id != "minecraft:shulker_box");
        // `fillBucket` and `emptyBucket` set the new cauldron with `setBlockAndUpdate`.
        let set = |sim: &mut Sim, to: Option<StateId>| {
            if let Some(to) = to {
                sim.set_block(pos, to, flag::ALL);
            }
            ItemUse::Done(true)
        };
        match (kind, h.item.as_str()) {
            // `addDefaultInteractions`.
            (_, "minecraft:lava_bucket") if under_water => ItemUse::Done(true),
            (_, "minecraft:lava_bucket") => set(self, plain("minecraft:lava_cauldron")),
            (_, "minecraft:water_bucket") => set(self, full("minecraft:water_cauldron")),
            (_, "minecraft:powder_snow_bucket") if under_water => ItemUse::Done(true),
            (_, "minecraft:powder_snow_bucket") => set(self, full("minecraft:powder_snow_cauldron")),
            (Cauldron::Empty, "minecraft:potion") if water_potion(held) => set(self, plain("minecraft:water_cauldron")),
            (Cauldron::Water | Cauldron::PowderSnow, "minecraft:bucket") if level == 3 => {
                set(self, plain("minecraft:cauldron"))
            }
            (Cauldron::Lava, "minecraft:bucket") => set(self, plain("minecraft:cauldron")),
            (Cauldron::Water, "minecraft:glass_bottle") => {
                self.lower_fill_level(pos, s);
                ItemUse::Done(true)
            }
            (Cauldron::Water, "minecraft:potion") if level < 3 && water_potion(held) => {
                set(self, Some(self.p.cycle(s, P::Level)))
            }
            // `bannerInteraction`: a banner with patterns loses its last one.
            (Cauldron::Water, _) if banner => {
                let patterned = matches!(component(held, "minecraft:banner_patterns"), Some(Nbt::List(l)) if !l.is_empty());
                if !patterned {
                    return ItemUse::TryEmptyHand;
                }
                self.lower_fill_level(pos, s);
                ItemUse::Done(true)
            }
            // `shulkerBoxInteraction`.
            (Cauldron::Water, _) if dyed_box => {
                self.lower_fill_level(pos, s);
                ItemUse::Done(true)
            }
            _ => ItemUse::TryEmptyHand,
        }
    }

    /// `LayeredCauldronBlock.lowerFillLevel`.
    fn lower_fill_level(&mut self, pos: Pos, s: StateId) {
        // A layered cauldron's `level` runs from 1, so its value index is one less.
        let level = self.p.index(s, P::Level);
        let n = if level == 0 {
            match self.p.data.block_index("minecraft:cauldron") {
                Some(b) => self.p.default_of(b),
                None => return,
            }
        } else {
            self.p.with_index(s, P::Level, level - 1)
        };
        self.set_block(pos, n, flag::ALL);
    }

    // Beehives.

    /// `BeehiveBlock.useItemOn`: shears or a bottle take the honey from a full hive.
    fn beehive_use(&mut self, pos: Pos, s: StateId, held: Option<&Stack>) -> ItemUse {
        let honey = self.p.data.get(s, "honey_level").and_then(|h| h.parse::<u32>().ok()).unwrap_or(0);
        let mut emptied = false;
        if honey >= 5 {
            if is(held, "minecraft:shears") {
                // `dropHoneycomb`: the `harvest_beehive` loot table gives three and draws nothing.
                self.pop_resource(pos, "minecraft:honeycomb", 3);
                emptied = true;
            } else if is(held, "minecraft:glass_bottle") {
                emptied = true;
            }
        }
        if !emptied {
            return ItemUse::TryEmptyHand;
        }
        let reset = self.p.data.with(s, "honey_level", "0");
        if !self.smokey_pos(pos) {
            // `angerNearbyBees` while bees are inside, then `releaseBeesAndResetHoneyLevel`.
            if matches!(self.be_tag(pos, "bees"), Some(Nbt::List(l)) if !l.is_empty()) {
                self.beehive_anger_nearby_bees(pos);
            }
            self.set_block(pos, reset, flag::ALL);
            self.release_bees(pos, s);
        } else {
            // `resetHoneyLevel`.
            self.set_block(pos, reset, flag::ALL);
        }
        ItemUse::Done(true)
    }

    /// `BeehiveBlockEntity.emptyAllLivingFromHive(player, state, EMERGENCY)`: the bees inside
    /// come out, by the hive's state `s` before its honey was taken. The simulator's player is not
    /// an entity, so none of them goes for it.
    pub(crate) fn release_bees(&mut self, pos: Pos, s: StateId) {
        self.beehive_empty(pos, s, None, crate::mob::kinds::BeeRelease::Emergency);
    }

    /// `CampfireBlock.isSmokeyPos`: a lit campfire up to five blocks below, its smoke not blocked.
    pub(crate) fn smokey_pos(&self, pos: Pos) -> bool {
        // `SHAPE_VIRTUAL_POST`: `Block.column(4.0, 0.0, 16.0)`.
        let post = [0.375, 0.0, 0.375, 0.625, 1.0, 0.625];
        let lit_campfire = |s: StateId| {
            self.p.info(s).has_tag("minecraft:campfires") && self.p.data.get(s, "lit") == Some("true")
        };
        for i in 1..=5 {
            let at = Pos::new(pos.x, pos.y - i, pos.z);
            let s = self.get(at);
            if lit_campfire(s) {
                return true;
            }
            let blocked = self.p.data.boxes(s).iter().any(|b| {
                b[0] < post[3] && b[3] > post[0] && b[1] < post[4] && b[4] > post[1] && b[2] < post[5] && b[5] > post[2]
            });
            if blocked {
                return lit_campfire(self.get(at.below()));
            }
        }
        false
    }

    // Cakes and campfires.

    /// `CakeBlock.useItemOn`: a candle goes on an uneaten cake.
    fn cake_use(&mut self, pos: Pos, s: StateId, held: Option<&Stack>) -> ItemUse {
        let bites = self.p.data.get(s, "bites").and_then(|b| b.parse::<u32>().ok()).unwrap_or(0);
        let candle = self.held_block(held).filter(|&b| self.p.info(self.p.default_of(b)).is_a("CandleBlock"));
        let (true, 0, Some(candle)) = (self.held_tagged(held, "minecraft:candles"), bites, candle) else {
            return ItemUse::TryEmptyHand;
        };
        // `CandleCakeBlock.byCandle`.
        let candle_id = self.p.info(self.p.default_of(candle)).id.clone();
        let cake = self.p.data.blocks.iter().find(|b| {
            b.is_a("CandleCakeBlock") && b.fields.get("candleBlock").and_then(|v| v.as_str()) == Some(&candle_id)
        });
        if let Some(b) = cake {
            let to = b.default_state;
            self.set_block(pos, to, flag::ALL);
        }
        ItemUse::Done(true)
    }

    /// `CampfireBlock.useItemOn`: food goes in a free slot; a shovel puts the fire out.
    fn campfire_use(&mut self, pos: Pos, s: StateId, held: Option<&Stack>) -> ItemUse {
        if self.bes.get(pos).is_some()
            && let Some(h) = held.filter(|h| self.p.data.cook("campfire_cooking", &h.item).is_some())
        {
            // `CampfireBlockEntity.placeFood`: the first free of its four slots.
            let Some(slot) = (0..4).find(|&i| self.slot_item(pos, i).is_none()) else { return ItemUse::Done(true) };
            self.put_in_slot(pos, slot, Some(&Stack { count: 1, ..h.clone() }));
            self.note(pos, "food on a campfire cooks by its block entity's ticker, which is not simulated");
            return ItemUse::Done(true);
        }
        if self.held_tagged(held, "minecraft:douses_campfires") && self.p.data.get(s, "lit") == Some("true") {
            // `douse` only shows smoke; then the fire goes out.
            self.set_block(pos, self.p.data.with(s, "lit", "false"), flag::ALL);
            return ItemUse::Done(true);
        }
        ItemUse::TryEmptyHand
    }

    // Signs.

    /// `SignBlockEntity.getSlotPlayerIsFacing`: whether the player, standing where the bench player
    /// stands to click (3.5 blocks back from the point it clicks, looking `facing`), faces the
    /// sign's front.
    fn facing_front(&self, pos: Pos, s: StateId, hit: [f64; 3], facing: Dir) -> bool {
        let info = self.p.info(s);
        let v = Pos::new(0, 0, 0).offset(facing);
        let (px, pz) = (hit[0] - v.x as f64 * 3.5, hit[2] - v.z as f64 * 3.5);
        let wall = info.is_a("WallSignBlock") || info.is_a("WallHangingSignBlock");
        let sign_yaw = if wall {
            match self.p.dir(s, P::Facing) {
                Dir::South => 0.0,
                Dir::West => 90.0,
                Dir::North => 180.0,
                _ => 270.0,
            }
        } else {
            // `RotationSegment.convertToDegrees`.
            self.p.data.get(s, "rotation").and_then(|r| r.parse::<f32>().ok()).unwrap_or(0.0) * 22.5
        };
        // `getSignHitboxCenterPosition`: a wall sign's middle sits against its wall.
        let (cx, cz) = if info.is_a("WallSignBlock") {
            let back = Pos::new(0, 0, 0).offset(self.p.dir(s, P::Facing).opposite());
            (0.5 + back.x as f64 * 0.4375, 0.5 + back.z as f64 * 0.4375)
        } else {
            (0.5, 0.5)
        };
        let xd = px - (pos.x as f64 + cx);
        let zd = pz - (pos.z as f64 + cz);
        let player_yaw = (crate::minecart::atan2(zd, xd) * 180.0f32 as f64 / std::f32::consts::PI as f64) as f32 - 90.0;
        crate::minecart::wrap_degrees(player_yaw - sign_yaw).abs() <= 90.0
    }

    /// The text on the side the player faces, and its key in the block entity's tag.
    fn sign_side(&self, pos: Pos, s: StateId, hit: [f64; 3], facing: Dir) -> (&'static str, Option<Nbt>) {
        let key = if self.facing_front(pos, s, hit, facing) { "front_text" } else { "back_text" };
        (key, self.be_tag(pos, key))
    }

    /// `SignBlockEntity.isWaxed`.
    fn sign_waxed(&self, pos: Pos) -> bool {
        matches!(self.be_tag(pos, "is_waxed"), Some(Nbt::Byte(b)) if b != 0)
    }

    /// `SignText.hasAnyClickCommands` on the side faced, for a waxed sign
    /// (`canExecuteClickCommands`): a message whose text names a `run_command` click event.
    fn sign_runs_commands(&self, pos: Pos, s: StateId, hit: [f64; 3], facing: Dir) -> bool {
        let (_, text) = self.sign_side(pos, s, hit, facing);
        self.sign_waxed(pos) && sign_messages(text.as_ref()).iter().any(|m| to_snbt(m).contains("run_command"))
    }

    /// `SignBlock.useItemOn`: dye, ink sacs and honeycomb change the text on the side the player
    /// faces. Click commands are not simulated.
    fn sign_use(&mut self, pos: Pos, s: StateId, held: Option<&Stack>, hit: [f64; 3], facing: Dir) -> ItemUse {
        if self.bes.get(pos).is_none() {
            return ItemUse::Done(false);
        }
        let Some(h) = held else { return ItemUse::TryEmptyHand };
        let dye = self.p.data.item(&h.item).is_some_and(|i| i.has_tag("minecraft:dyes")) && h.item.ends_with("_dye");
        let applicator = dye || matches!(h.item.as_str(), "minecraft:glow_ink_sac" | "minecraft:ink_sac" | "minecraft:honeycomb");
        if !applicator || self.sign_waxed(pos) {
            return ItemUse::TryEmptyHand;
        }
        let (key, text) = self.sign_side(pos, s, hit, facing);
        let mut text = match text {
            Some(Nbt::Compound(m)) => m,
            _ => Default::default(),
        };
        // `SignApplicator.canApplyToSign`: the side has some text; honeycomb always applies.
        let has_message = sign_messages(Some(&Nbt::Compound(text.clone()))).iter().any(|m| !message_empty(m));
        let flag_of = |t: &std::collections::HashMap<String, Nbt>, k: &str| matches!(t.get(k), Some(Nbt::Byte(b)) if *b != 0);
        // `tryApplyToSign`: true when it changes something.
        let applied = match h.item.as_str() {
            "minecraft:honeycomb" => {
                self.set_be_tag(pos, "is_waxed", Some(Nbt::Byte(1)));
                true
            }
            _ if !has_message => false,
            "minecraft:glow_ink_sac" | "minecraft:ink_sac" => {
                let glow = h.item == "minecraft:glow_ink_sac";
                let changed = flag_of(&text, "has_glowing_text") != glow;
                text.insert("has_glowing_text".into(), Nbt::Byte(glow as i8));
                changed
            }
            item => {
                let colour = item.trim_start_matches("minecraft:").trim_end_matches("_dye").to_string();
                let now = match text.get("color") {
                    Some(Nbt::String(c)) => c.clone(),
                    _ => "black".to_string(),
                };
                text.insert("color".into(), Nbt::String(colour.clone()));
                now != colour
            }
        };
        if !applied {
            return ItemUse::TryEmptyHand;
        }
        if h.item != "minecraft:honeycomb" {
            self.set_be_tag(pos, key, Some(Nbt::Compound(text)));
        }
        if sign_messages(self.be_tag(pos, key).as_ref()).iter().any(|m| to_snbt(m).contains("click_event")) {
            self.note(pos, "a sign's click commands are not simulated");
        }
        ItemUse::Done(true)
    }

    /// `SignBlock.useWithoutItem`: a waxed sign only runs its click commands; an unwaxed one opens
    /// its editor.
    pub(crate) fn sign_use_without_item(&mut self, pos: Pos, s: StateId, hit: [f64; 3], facing: Dir) -> bool {
        if self.bes.get(pos).is_none() {
            return false;
        }
        let (_, text) = self.sign_side(pos, s, hit, facing);
        let messages = sign_messages(text.as_ref());
        let commands = messages.iter().any(|m| to_snbt(m).contains("click_event"));
        if commands {
            self.note(pos, "a sign's click commands are not simulated");
        }
        if self.sign_waxed(pos) || commands {
            return true;
        }
        // `hasEditableText`: plain text only.
        if messages.iter().all(message_plain) {
            self.note(pos, "opens the sign editor, which is not simulated");
            return true;
        }
        false
    }

    // Bookshelves, pots, jukeboxes and lecterns.

    /// `ChiseledBookShelfBlock.useItemOn`: a book goes in the empty slot clicked.
    fn add_book(&mut self, pos: Pos, s: StateId, held: Option<&Stack>, face: Dir, hit: [f64; 3]) -> ItemUse {
        if self.bes.get(pos).is_none() {
            return ItemUse::Done(false);
        }
        let Some(h) = held.filter(|_| self.held_tagged(held, "minecraft:bookshelf_books")) else {
            return ItemUse::TryEmptyHand;
        };
        let Some(slot) = self.hit_slot(s, face, hit, pos, 2, 3) else { return ItemUse::Done(false) };
        if self.p.data.get(s, &format!("slot_{slot}_occupied")) == Some("true") {
            return ItemUse::TryEmptyHand;
        }
        // `ChiseledBookShelfBlockEntity.setItem`, then `updateState`.
        self.put_in_slot(pos, slot, Some(&Stack { count: 1, ..h.clone() }));
        self.set_be_tag(pos, "last_interacted_slot", Some(Nbt::Int(slot)));
        let n = self.p.data.with(s, &format!("slot_{slot}_occupied"), "true");
        self.set_block(pos, n, flag::ALL);
        ItemUse::Done(true)
    }

    /// The stack in slot `slot` of a block entity's saved `Items`.
    fn slot_item(&self, pos: Pos, slot: i32) -> Option<Nbt> {
        match self.be_tag(pos, "Items") {
            Some(Nbt::List(l)) => {
                l.into_iter().find(|it| matches!(it, Nbt::Compound(m) if slot_of(m.get("Slot")) == Some(slot)))
            }
            _ => None,
        }
    }

    /// Puts `stack`, or nothing, in slot `slot` of a block entity's saved `Items`. Returns whether a
    /// stack was there.
    fn put_in_slot(&mut self, pos: Pos, slot: i32, stack: Option<&Stack>) -> bool {
        let mut items = match self.be_tag(pos, "Items") {
            Some(Nbt::List(l)) => l,
            _ => Vec::new(),
        };
        let before = items.len();
        items.retain(|it| !matches!(it, Nbt::Compound(m) if slot_of(m.get("Slot")) == Some(slot)));
        let removed = items.len() != before;
        if let Some(st) = stack
            && let Nbt::Compound(mut tag) = stack_to_nbt(st)
        {
            tag.insert("Slot".into(), Nbt::Byte(slot as i8));
            items.push(Nbt::Compound(tag));
        }
        self.set_be_tag(pos, "Items", Some(Nbt::List(items)));
        removed
    }

    /// `SelectableSlotContainer.getHitSlot`: which of `rows` by `columns` slots on the block's front
    /// the click hit.
    pub(crate) fn hit_slot(&self, s: StateId, face: Dir, hit: [f64; 3], pos: Pos, rows: i32, columns: i32) -> Option<i32> {
        let facing = self.p.dir(s, P::Facing);
        // `getRelativeHitCoordinatesForBlockFace`.
        if face != facing {
            return None;
        }
        let at = pos.offset(face);
        let (rx, ry, rz) = (hit[0] - at.x as f64, hit[1] - at.y as f64, hit[2] - at.z as f64);
        let (x, y) = match face {
            Dir::North => ((1.0 - rx) as f32, ry as f32),
            Dir::South => (rx as f32, ry as f32),
            Dir::West => (rz as f32, ry as f32),
            Dir::East => ((1.0 - rz) as f32, ry as f32),
            _ => return None,
        };
        let section = |c: f32, n: i32| ((c * 16.0 / (16.0 / n as f32)).floor() as i32).clamp(0, n - 1);
        Some(section(x, columns) + section(1.0 - y, rows) * columns)
    }

    /// `DecoratedPotBlock.useItemOn`: one of the held item goes in, if the pot is empty or holds
    /// the same and has room; the pot wobbles.
    fn pot_insert(&mut self, pos: Pos, s: StateId, held: Option<&Stack>) -> ItemUse {
        if self.bes.get(pos).is_none() {
            return ItemUse::Done(false);
        }
        let Some(h) = held else { return ItemUse::TryEmptyHand };
        let inside = self.be_tag(pos, "item").and_then(|i| self.stack_from_nbt(&i));
        let fits = match &inside {
            None => true,
            Some(p) => p.same_kind(h) && p.count < p.max,
        };
        if !fits {
            return ItemUse::TryEmptyHand;
        }
        // `wobble(POSITIVE)`.
        self.block_event(pos, self.block(s), 1, 0);
        let now = match inside {
            Some(mut p) => {
                p.count += 1;
                p
            }
            None => Stack { count: 1, ..h.clone() },
        };
        self.set_be_tag(pos, "item", Some(stack_to_nbt(&now)));
        // `setChanged`.
        self.block_entity_changed(pos);
        ItemUse::Done(true)
    }

    /// `FlowerPotBlock.useItemOn`: a plant goes in an empty pot.
    fn pot_plant(&mut self, pos: Pos, s: StateId, held: Option<&Stack>) -> ItemUse {
        // `POTTED_BY_CONTENT`: the pot whose `potted` is the item's block.
        let content = self.held_block(held).map(|b| self.p.info(self.p.default_of(b)).id.clone());
        let potted = content.and_then(|c| {
            self.p.data.blocks.iter().find(|b| {
                b.id != "minecraft:flower_pot"
                    && b.is_a("FlowerPotBlock")
                    && b.fields.get("potted").and_then(|v| v.as_str()) == Some(&c)
            })
        });
        let Some(potted) = potted.map(|b| b.default_state) else { return ItemUse::TryEmptyHand };
        if self.p.info(s).id != "minecraft:flower_pot" {
            return ItemUse::Done(true);
        }
        self.set_block(pos, potted, flag::ALL);
        ItemUse::Done(true)
    }

    /// `JukeboxBlock.useItemOn`: `JukeboxPlayable.tryInsertIntoJukebox` puts a record in and
    /// starts its song.
    fn insert_record(&mut self, pos: Pos, s: StateId, held: Option<&Stack>) -> ItemUse {
        if self.p.data.get(s, "has_record") == Some("true") {
            return ItemUse::TryEmptyHand;
        }
        let Some(h) = held.filter(|h| self.p.data.jukebox_songs.iter().any(|(i, ..)| *i == h.item)) else {
            return ItemUse::TryEmptyHand;
        };
        if self.bes.get(pos).is_some() {
            // `JukeboxBlockEntity.setTheItem`.
            let mut one = h.clone();
            one.count = 1;
            self.set_be_tag(pos, "RecordItem", Some(stack_to_nbt(&one)));
            // `notifyItemChangedInJukebox`.
            self.set_block(pos, self.p.data.with(s, "has_record", "true"), flag::CLIENTS);
            // `JukeboxSongPlayer.play`, then `onSongChanged`.
            self.set_be_tag(pos, "ticks_since_song_started", Some(Nbt::Long(0)));
            self.update_neighbors_at(pos, self.block(s));
            self.block_entity_changed(pos);
        }
        ItemUse::Done(true)
    }

    /// `LecternBlock.useItemOn`: a book goes on an empty lectern.
    fn lectern_use(&mut self, pos: Pos, s: StateId, held: Option<&Stack>) -> ItemUse {
        if self.p.flag(s, P::HasBook) {
            return ItemUse::TryEmptyHand;
        }
        let Some(h) = held else { return ItemUse::Done(false) };
        if !self.held_tagged(held, "minecraft:lectern_books") {
            return ItemUse::TryEmptyHand;
        }
        // `tryPlaceBook`, `placeBook`: `setBook`, then `resetBookState`.
        if self.bes.get(pos).is_some() {
            let mut one = h.clone();
            one.count = 1;
            self.set_be_tag(pos, "Book", Some(stack_to_nbt(&one)));
            self.set_be_tag(pos, "Page", Some(Nbt::Int(0)));
            let n = self.p.with_flag(self.p.with_flag(s, P::Powered, false), P::HasBook, true);
            self.set_block(pos, n, flag::ALL);
            // `updateBelow`.
            self.update_neighbors_at(pos.below(), self.block(s));
        }
        ItemUse::Done(true)
    }

    // Pumpkins, statues and shelves.

    /// `PumpkinBlock.useItemOn`: shears carve the pumpkin toward the face clicked, or toward the
    /// player for the top and bottom, and four seeds fly out that way.
    fn carve_pumpkin(&mut self, pos: Pos, held: Option<&Stack>, face: Dir, facing: Dir) -> ItemUse {
        if !is(held, "minecraft:shears") {
            return ItemUse::TryEmptyHand;
        }
        // `Entity.getDirection`: a player looking straight up or down keeps the yaw 0, south.
        let looking = if facing.is_horizontal() { facing } else { Dir::South };
        let dir = if face.axis() == rdk_core::Axis::Y { looking.opposite() } else { face };
        let v = Pos::new(0, 0, 0).offset(dir);
        let at = [pos.x as f64 + 0.5 + v.x as f64 * 0.65, pos.y as f64 + 0.1, pos.z as f64 + 0.5 + v.z as f64 * 0.65];
        // The `carve_pumpkin` loot table gives four seeds and draws nothing.
        let seeds = self.held("minecraft:pumpkin_seeds");
        let i = self.spawn_item(at, Stack { count: 4, ..seeds }, 0);
        let vx = 0.05 * v.x as f64 + self.random.next_double() * 0.02;
        let vz = 0.05 * v.z as f64 + self.random.next_double() * 0.02;
        self.entities[i].vel = [vx, 0.05, vz];
        self.chance(pos, "the seeds fly out at a speed drawn by chance");
        if let Some(b) = self.p.data.block_index("minecraft:carved_pumpkin") {
            let carved = self.p.with_dir(self.p.default_of(b), P::Facing, dir);
            self.set_block(pos, carved, flag::ALL | flag::IMMEDIATE);
        }
        ItemUse::Done(true)
    }

    /// `CopperGolemStatueBlock.updatePose`: the next pose.
    fn statue_next_pose(&mut self, pos: Pos, s: StateId) {
        let poses = ["standing", "sitting", "running", "star"];
        let now = self.p.data.get(s, "copper_golem_pose").unwrap_or("standing");
        let i = poses.iter().position(|p| *p == now).unwrap_or(0);
        let next = self.p.data.with(s, "copper_golem_pose", poses[(i + 1) % poses.len()]);
        self.set_block(pos, next, flag::ALL);
    }

    /// `WeatheringCopperGolemStatueBlock.useItemOn`: an axe turns an unweathered statue back into a
    /// copper golem; honeycomb waxes it by its own `useOn`; anything else changes its pose.
    fn weathering_statue_use(&mut self, pos: Pos, s: StateId, held: Option<&Stack>) -> ItemUse {
        if self.bes.get(pos).is_none() {
            return ItemUse::Done(false);
        }
        if !self.held_tagged(held, "minecraft:axes") {
            if is(held, "minecraft:honeycomb") {
                return ItemUse::Done(false);
            }
            self.statue_next_pose(pos, s);
            return ItemUse::Done(true);
        }
        let age = self.p.info(s).fields.get("weatheringState").and_then(|v| v.as_str()).unwrap_or("unaffected");
        if age == "unaffected" {
            // `removeStatue` makes the golem.
            self.note(pos, "the statue comes alive as a copper golem, which is not simulated");
            self.remove_block(pos, false);
            return ItemUse::Done(true);
        }
        ItemUse::Done(false)
    }

    /// `ShelfBlock.useItemOn`: an unpowered shelf swaps the slot clicked with the held stack; a
    /// powered one swaps its row with the player's hotbar.
    fn shelf_use(&mut self, pos: Pos, s: StateId, held: Option<&Stack>, face: Dir, hit: [f64; 3]) -> ItemUse {
        if self.bes.get(pos).is_none() {
            return ItemUse::Done(false);
        }
        let Some(slot) = self.hit_slot(s, face, hit, pos, 1, 3) else { return ItemUse::Done(false) };
        if self.p.flag(s, P::Powered) {
            self.note(pos, "a powered shelf swaps with the player's hotbar, which is not simulated");
            return ItemUse::Done(true);
        }
        // `swapSingleItem`: `swapItemNoUpdate`, then `setChanged`.
        let removed = self.put_in_slot(pos, slot, held);
        self.block_entity_changed(pos);
        if removed {
            self.note(pos, "the item taken from the shelf goes to the player, which is not simulated");
        } else if held.is_none() {
            return ItemUse::Done(false);
        }
        ItemUse::Done(true)
    }

    /// `BlockPlaceContext.canPlace` for the held block item clicked against `pos`.
    fn can_place_against(&self, pos: Pos, held: Option<&Stack>, face: Dir, hit: [f64; 3], facing: Dir) -> bool {
        let item = held.map(|h| h.item.clone()).unwrap_or_default();
        let click = Click { clicked: pos, face, hit, look: facing, pitch: 0.0, sneak: false, supported: true };
        let probe = Ctx { click, pos, replace_clicked: true, item: item.clone() };
        if self.replaceable_by(self.get(pos), &probe) {
            return true;
        }
        let at = pos.offset(face);
        let ctx = Ctx { click, pos: at, replace_clicked: false, item };
        self.replaceable_by(self.get(at), &ctx)
    }
}

/// A sign side's four messages, as saved in its `messages`.
fn sign_messages(text: Option<&Nbt>) -> Vec<Nbt> {
    match text {
        Some(Nbt::Compound(m)) => match m.get("messages") {
            Some(Nbt::List(l)) => l.clone(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// `Component.getString().isEmpty()` for a saved message: plain text, or a compound whose text
/// and extras are empty.
fn message_empty(m: &Nbt) -> bool {
    match m {
        Nbt::String(s) => s.is_empty() || s == "\"\"",
        Nbt::Compound(c) => {
            matches!(c.get("text"), Some(Nbt::String(t)) if t.is_empty())
                && c.get("extra").is_none_or(|e| matches!(e, Nbt::List(l) if l.iter().all(message_empty)))
        }
        Nbt::List(l) => l.iter().all(message_empty),
        _ => false,
    }
}

/// Whether a saved message is `PlainTextContents`: text, not a translation, score, selector,
/// key, NBT path or object.
fn message_plain(m: &Nbt) -> bool {
    match m {
        Nbt::Compound(c) => {
            !["translate", "score", "selector", "keybind", "nbt", "object"].iter().any(|k| c.contains_key(*k))
        }
        _ => true,
    }
}

/// A stack as the game saves it: `{id, count, components}`.
pub(crate) fn stack_to_nbt(st: &Stack) -> Nbt {
    let mut m = std::collections::HashMap::new();
    m.insert("id".to_string(), Nbt::String(st.item.clone()));
    m.insert("count".to_string(), Nbt::Int(st.count as i32));
    if let Some(c) = st.components.as_deref().and_then(|c| rdk_core::nbt::from_snbt(c).ok()) {
        m.insert("components".to_string(), c);
    }
    Nbt::Compound(m)
}

pub(crate) fn slot_of(v: Option<&Nbt>) -> Option<i32> {
    match v {
        Some(Nbt::Byte(n)) => Some(*n as i32),
        Some(Nbt::Int(n)) => Some(*n),
        _ => None,
    }
}

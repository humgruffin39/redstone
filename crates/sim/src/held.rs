//! What a player's held item does to the block it is used on: each class's `useItemOn`, which
//! `ServerPlayerGameMode.useItemOn` runs before `useWithoutItem`. A player entity uses up its item
//! and takes back what the block gives; the bench player has no inventory for either.

use crate::Sim;
use crate::blocks::P;
use crate::level::flag;
use crate::placing::{Click, Ctx};
use crate::vibration::{Context, GameEvent};
use crate::world::Stack;
use rdk_core::data::StateId;
use rdk_core::nbt::Nbt;
use rdk_core::{Dir, Pos};

/// What a `useItemOn` gives back.
pub(crate) enum ItemUse {
    /// The click stops here: true when it counts as used (`consumesAction`), false for `PASS`,
    /// after which only the item's own `useOn` would run.
    Done(bool),
    /// `CONSUME`: used, without a swing of the arm.
    Consume,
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
pub(crate) fn component(held: Option<&Stack>, key: &str) -> Option<Nbt> {
    let text = held?.components.as_deref()?;
    match rdk_core::nbt::from_snbt(text).ok()? {
        Nbt::Compound(mut m) => m.remove(key),
        _ => None,
    }
}

/// `PotionContents.is(Potions.WATER)` for a potion's `potion_contents`, written as the potion's id
/// or as `{potion: id}`.
pub(crate) fn water_potion(held: Option<&Stack>) -> bool {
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

/// The stack without the component `key`.
fn without_component(st: &Stack, key: &str) -> Stack {
    edit_components(st, |m| {
        m.remove(key);
    })
}

/// `BannerPatternLayers.removeLast` on one of the banner.
fn without_last_pattern(st: &Stack) -> Stack {
    let one = Stack { count: 1, ..st.clone() };
    edit_components(&one, |m| {
        if let Some(Nbt::List(l)) = m.get_mut("minecraft:banner_patterns") {
            l.pop();
            if l.is_empty() {
                m.remove("minecraft:banner_patterns");
            }
        }
    })
}

/// The stack with its components changed by `f`; none left is no component text at all.
pub(crate) fn edit_components(st: &Stack, f: impl FnOnce(&mut std::collections::HashMap<String, Nbt>)) -> Stack {
    let mut m = match st.components.as_deref().and_then(|c| rdk_core::nbt::from_snbt(c).ok()) {
        Some(Nbt::Compound(m)) => m,
        _ => Default::default(),
    };
    f(&mut m);
    let components = (!m.is_empty()).then(|| rdk_core::nbt::to_snbt(&Nbt::Compound(m)));
    Stack { components, ..st.clone() }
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
    pub(crate) fn held_block(&self, held: Option<&Stack>) -> Option<u32> {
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
            // `CandleBlock.useItemOn`: an empty hand puts lit candles out.
            "CandleBlock" if held.is_none() && lit && self.actor_may_build() => {
                self.extinguish(pos, s);
                self.player_event(GameEvent::BlockChange, pos, None);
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
                    self.player_event(GameEvent::BlockChange, pos, None);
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
                        self.composter_add_layer(pos, &item, Some(self.actor_source()));
                        self.hand_consume(1);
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
                self.redstone_ore_interact(s, pos);
                let places = self.held_block(held).is_some() && self.can_place_against(pos, held, face, hit, facing);
                ItemUse::Done(!places)
            }
            // `RespawnAnchorBlock.useItemOn`: glowstone charges it, from the off hand too when the
            // main hand has none.
            "RespawnAnchorBlock" => {
                let charges = self.p.data.get(s, "charges").and_then(|c| c.parse::<u32>().ok()).unwrap_or(0);
                if is(held, "minecraft:glowstone") && charges < 4 {
                    self.respawn_anchor_charge(pos, s, Some(self.actor_source()));
                    self.hand_consume(1);
                    ItemUse::Done(true)
                } else if charges < 4 && !self.actor_off_hand() && is(self.actor_off_hand_item(), "minecraft:glowstone") {
                    ItemUse::Done(false)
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
                // `TntBlock.prime`: in adventure mode the item must be able to break the TNT.
                let lights = match (self.actor().filter(|&i| !self.may_build(i)), held) {
                    (Some(_), Some(h)) => self.adventure_allows(h, "minecraft:can_break", pos),
                    _ => true,
                };
                if lights && self.prime_tnt(pos, Some(self.actor_source())) {
                    if let (Some(i), Some(h)) = (self.actor(), held) {
                        self.award_used(i, &h.item);
                    }
                    self.set_block(pos, self.air(), flag::ALL | flag::IMMEDIATE);
                    // RANDOM: `FlintAndSteelItem.playSound`, `nextFloat() * 0.4F + 0.8F`.
                    self.random.next_float();
                    if is(held, "minecraft:flint_and_steel") {
                        self.hand_hurt(1);
                    } else {
                        // RANDOM: `FireChargeItem.playSound`, `nextFloat() - nextFloat()`.
                        self.random.next_float();
                        self.hand_consume(1);
                    }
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
                    if let Some(a) = self.acting {
                        self.use_vault(pos, a.uid, a.hand);
                        return ItemUse::Done(true);
                    }
                    self.note(pos, "a vault takes a key only from a player entity (`use_vault`), so the bench player's is not simulated");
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
            self.hand_set(Some(without_component(h, "minecraft:dyed_color")));
            self.lower_fill_level(pos, s);
            return ItemUse::Done(true);
        }
        let item_block = self.held_block(held).map(|b| self.p.info(self.p.default_of(b)));
        let banner = item_block.is_some_and(|b| b.is_a("BannerBlock"));
        let dyed_box = item_block.is_some_and(|b| b.is_a("ShulkerBoxBlock") && b.id != "minecraft:shulker_box");
        // `fillBucket` and `emptyBucket`: the hand gets what is left, the new cauldron is set with
        // `setBlockAndUpdate`, and a game event with no source follows.
        let set = |sim: &mut Sim, left: &str, to: Option<StateId>, event: GameEvent| {
            let left = sim.stack_of(left);
            sim.hand_fill(left, true);
            if let Some(to) = to {
                sim.set_block(pos, to, flag::ALL);
            }
            sim.game_event_at(event, pos, Context::default());
            ItemUse::Done(true)
        };
        let (pickup, place) = (GameEvent::FluidPickup, GameEvent::FluidPlace);
        let bucket = "minecraft:bucket";
        match (kind, h.item.as_str()) {
            // `addDefaultInteractions`.
            (_, "minecraft:lava_bucket") if under_water => ItemUse::Consume,
            (_, "minecraft:lava_bucket") => set(self, bucket, plain("minecraft:lava_cauldron"), place),
            (_, "minecraft:water_bucket") => set(self, bucket, full("minecraft:water_cauldron"), place),
            (_, "minecraft:powder_snow_bucket") if under_water => ItemUse::Consume,
            (_, "minecraft:powder_snow_bucket") => set(self, bucket, full("minecraft:powder_snow_cauldron"), place),
            (Cauldron::Empty, "minecraft:potion") if water_potion(held) => {
                set(self, "minecraft:glass_bottle", plain("minecraft:water_cauldron"), place)
            }
            (Cauldron::Water | Cauldron::PowderSnow, "minecraft:bucket") if level == 3 => {
                let filled = if kind == Cauldron::Water { "minecraft:water_bucket" } else { "minecraft:powder_snow_bucket" };
                set(self, filled, plain("minecraft:cauldron"), pickup)
            }
            (Cauldron::Lava, "minecraft:bucket") => {
                set(self, "minecraft:lava_bucket", plain("minecraft:cauldron"), pickup)
            }
            (Cauldron::Water, "minecraft:glass_bottle") => {
                let water = Stack {
                    components: Some("{\"minecraft:potion_contents\":{potion:\"minecraft:water\"}}".to_string()),
                    ..self.stack_of("minecraft:potion")
                };
                self.hand_fill(water, true);
                self.lower_fill_level(pos, s);
                self.game_event_at(pickup, pos, Context::default());
                ItemUse::Done(true)
            }
            (Cauldron::Water, "minecraft:potion") if level < 3 && water_potion(held) => {
                set(self, "minecraft:glass_bottle", Some(self.p.cycle(s, P::Level)), place)
            }
            // `bannerInteraction`: a banner with patterns loses its last one.
            (Cauldron::Water, _) if banner => {
                let patterned = matches!(component(held, "minecraft:banner_patterns"), Some(Nbt::List(l)) if !l.is_empty());
                if !patterned {
                    return ItemUse::TryEmptyHand;
                }
                self.hand_fill(without_last_pattern(h), false);
                self.lower_fill_level(pos, s);
                ItemUse::Done(true)
            }
            // `shulkerBoxInteraction`.
            (Cauldron::Water, _) if dyed_box => {
                let plain_box = Stack { item: "minecraft:shulker_box".to_string(), count: 1, ..h.clone() };
                self.hand_fill(plain_box, false);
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
        self.game_event_at(GameEvent::BlockChange, pos, Context::state(n));
    }

    // Beehives.

    /// `BeehiveBlock.useItemOn`: shears or a bottle take the honey from a full hive.
    fn beehive_use(&mut self, pos: Pos, s: StateId, held: Option<&Stack>) -> ItemUse {
        let honey = self.p.data.get(s, "honey_level").and_then(|h| h.parse::<u32>().ok()).unwrap_or(0);
        let mut emptied = false;
        if honey >= 5 {
            if is(held, "minecraft:shears") {
                // `dropHoneycomb`: the `harvest/beehive` loot table gives three and draws nothing.
                self.pop_resource(pos, "minecraft:honeycomb", 3);
                self.hand_hurt(1);
                emptied = true;
                self.player_event(GameEvent::Shear, pos, None);
            } else if is(held, "minecraft:glass_bottle") {
                // `ItemStack.shrink`: the bottle is used up in creative too.
                let honey = self.stack_of("minecraft:honey_bottle");
                self.hand_set(held.map(|h| Stack { count: h.count - 1, ..h.clone() }));
                if self.hand_get().is_none() {
                    self.hand_set(Some(honey));
                } else {
                    self.actor_give(honey);
                }
                emptied = true;
                self.player_event(GameEvent::FluidPickup, pos, None);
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
    /// come out, by the hive's state `s` before its honey was taken. They go for a player entity
    /// near them.
    pub(crate) fn release_bees(&mut self, pos: Pos, s: StateId) {
        self.beehive_empty(pos, s, self.actor(), crate::mob::kinds::BeeRelease::Emergency);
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
            self.hand_consume(1);
            self.set_block(pos, to, flag::ALL);
            self.player_event(GameEvent::BlockChange, pos, None);
        }
        ItemUse::Done(true)
    }

    /// `CampfireBlock.useItemOn`: food goes in a free slot; a shovel puts the fire out.
    fn campfire_use(&mut self, pos: Pos, s: StateId, held: Option<&Stack>) -> ItemUse {
        if self.bes.get(pos).is_some()
            && let Some(h) = held.filter(|h| self.p.data.cook("campfire_cooking", &h.item).is_some())
        {
            if !self.campfire_place_food(pos, h) {
                return ItemUse::Consume;
            }
            self.hand_consume(1);
            self.player_event(GameEvent::BlockChange, pos, Some(s));
            self.block_entity_changed(pos);
            return ItemUse::Done(true);
        }
        if self.held_tagged(held, "minecraft:douses_campfires") && self.p.data.get(s, "lit") == Some("true") {
            // `douse`: its game event, then the fire goes out.
            self.player_event(GameEvent::BlockChange, pos, None);
            self.set_block(pos, self.p.data.with(s, "lit", "false"), flag::ALL);
            self.hand_hurt(1);
            return ItemUse::Done(true);
        }
        ItemUse::TryEmptyHand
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
        self.hand_consume(1);
        self.put_in_slot(pos, slot, Some(&Stack { count: 1, ..h.clone() }));
        self.set_be_tag(pos, "last_interacted_slot", Some(Nbt::Int(slot)));
        let n = self.p.data.with(s, &format!("slot_{slot}_occupied"), "true");
        self.set_block(pos, n, flag::ALL);
        self.game_event_at(GameEvent::BlockChange, pos, Context::state(n));
        ItemUse::Done(true)
    }

    /// The stack in slot `slot` of a block entity's saved `Items`.
    pub(crate) fn slot_item(&self, pos: Pos, slot: i32) -> Option<Nbt> {
        match self.be_tag(pos, "Items") {
            Some(Nbt::List(l)) => {
                l.into_iter().find(|it| matches!(it, Nbt::Compound(m) if slot_of(m.get("Slot")) == Some(slot)))
            }
            _ => None,
        }
    }

    /// Puts `stack`, or nothing, in slot `slot` of a block entity's saved `Items`. Returns whether a
    /// stack was there.
    pub(crate) fn put_in_slot(&mut self, pos: Pos, slot: i32, stack: Option<&Stack>) -> bool {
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
        self.hand_consume(1);
        self.set_be_tag(pos, "item", Some(stack_to_nbt(&now)));
        // `setChanged`.
        self.block_entity_changed(pos);
        self.player_event(GameEvent::BlockChange, pos, None);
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
            return ItemUse::Consume;
        }
        self.set_block(pos, potted, flag::ALL);
        self.player_event(GameEvent::BlockChange, pos, None);
        self.hand_consume(1);
        ItemUse::Done(true)
    }

    /// `JukeboxBlock.useItemOn`: `JukeboxPlayable.tryInsertIntoJukebox` puts a record in and
    /// starts its song.
    fn insert_record(&mut self, pos: Pos, s: StateId, held: Option<&Stack>) -> ItemUse {
        if self.p.data.get(s, "has_record") == Some("true") {
            return ItemUse::TryEmptyHand;
        }
        let Some(h) = held.filter(|h| self.stack_component(h, "minecraft:jukebox_playable").is_some()) else {
            return ItemUse::TryEmptyHand;
        };
        if self.bes.get(pos).is_some() {
            let one = Stack { count: 1, ..h.clone() };
            self.hand_consume(1);
            self.jukebox_set_item(pos, Some(&one));
            self.player_event(GameEvent::BlockChange, pos, Some(s));
        }
        ItemUse::Done(true)
    }

    /// `LecternBlock.useItemOn`: a book goes on an empty lectern.
    fn lectern_use(&mut self, pos: Pos, s: StateId, held: Option<&Stack>) -> ItemUse {
        if self.p.flag(s, P::HasBook) {
            return ItemUse::TryEmptyHand;
        }
        let Some(h) = held else {
            return if self.actor_off_hand() { ItemUse::TryEmptyHand } else { ItemUse::Done(false) };
        };
        if !self.held_tagged(held, "minecraft:lectern_books") {
            return ItemUse::TryEmptyHand;
        }
        // `tryPlaceBook`.
        if self.bes.get(pos).is_some() {
            let by = self.actor_source();
            self.lectern_place_book(pos, s, h, Some(by));
            self.hand_consume(1);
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
        // The `carve/pumpkin` loot table gives four seeds and draws nothing.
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
        self.hand_hurt(1);
        self.player_event(GameEvent::Shear, pos, None);
        ItemUse::Done(true)
    }

    /// `CopperGolemStatueBlock.updatePose`: the next pose.
    fn statue_next_pose(&mut self, pos: Pos, s: StateId) {
        let poses = ["standing", "sitting", "running", "star"];
        let now = self.p.data.get(s, "copper_golem_pose").unwrap_or("standing");
        let i = poses.iter().position(|p| *p == now).unwrap_or(0);
        let next = self.p.data.with(s, "copper_golem_pose", poses[(i + 1) % poses.len()]);
        self.set_block(pos, next, flag::ALL);
        self.player_event(GameEvent::BlockChange, pos, None);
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
            self.hand_hurt(1);
            self.statue_to_copper_golem(pos, s);
            return ItemUse::Done(true);
        }
        ItemUse::Done(false)
    }

    /// `ShelfBlock.useItemOn`: an unpowered shelf swaps the slot clicked with the held stack; a
    /// powered one swaps its row with the player's hotbar.
    fn shelf_use(&mut self, pos: Pos, s: StateId, held: Option<&Stack>, face: Dir, hit: [f64; 3]) -> ItemUse {
        if self.bes.get(pos).is_none() || self.actor_off_hand() {
            return ItemUse::Done(false);
        }
        let Some(slot) = self.hit_slot(s, face, hit, pos, 1, 3) else { return ItemUse::Done(false) };
        if self.p.flag(s, P::Powered) {
            if let Some(i) = self.actor() {
                return if self.shelf_swap_hotbar(pos, i) { ItemUse::Done(true) } else { ItemUse::Consume };
            }
            self.note(pos, "a powered shelf swaps with the player's hotbar, which is not simulated");
            return ItemUse::Done(true);
        }
        // `swapSingleItem`: `swapItemNoUpdate`, then `setChanged(ITEM_INTERACT_FINISH)`. The items
        // with `USE_EFFECTS` that make no vibration are the spears.
        let there = self.slot_item(pos, slot).and_then(|t| self.stack_from_nbt(&t));
        self.put_in_slot(pos, slot, held);
        let to_hand = if there.is_none() && self.actor_creative() { held.cloned() } else { there.clone() };
        self.hand_set(to_hand.clone());
        self.block_entity_changed(pos);
        if !to_hand.is_some_and(|t| t.item.ends_with("_spear")) {
            self.game_event_at(GameEvent::ItemInteractFinish, pos, Context::state(s));
        }
        ItemUse::Done(there.is_some() || held.is_some())
    }

    /// `BlockPlaceContext.canPlace` for the held block item clicked against `pos`.
    fn can_place_against(&self, pos: Pos, held: Option<&Stack>, face: Dir, hit: [f64; 3], facing: Dir) -> bool {
        let item = held.map(|h| h.item.clone()).unwrap_or_default();
        let click = Click { clicked: pos, face, hit, look: facing, pitch: 0.0, sneak: self.actor_sneaks(), supported: true, rot: self.actor_rotation() };
        let probe = Ctx { click, pos, replace_clicked: true, item: item.clone(), directional: None };
        if self.replaceable_by(self.get(pos), &probe) {
            return true;
        }
        let at = pos.offset(face);
        let ctx = Ctx { click, pos: at, replace_clicked: false, item, directional: None };
        self.replaceable_by(self.get(at), &ctx)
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

/// `ItemStackTemplate.CODEC`, which keeps a stack inside a component: a count of 1 is left out.
pub(crate) fn template_to_nbt(st: &Stack) -> Nbt {
    let mut tag = stack_to_nbt(st);
    if let Nbt::Compound(m) = &mut tag
        && st.count == 1
    {
        m.remove("count");
    }
    tag
}

pub(crate) fn slot_of(v: Option<&Nbt>) -> Option<i32> {
    match v {
        Some(Nbt::Byte(n)) => Some(*n as i32),
        Some(Nbt::Int(n)) => Some(*n),
        _ => None,
    }
}

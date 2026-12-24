//! `useItemOn` of each block class, which `ServerPlayerGameMode.useItemOn` runs before
//! `useWithoutItem`. A player entity uses up its item and takes back what the block gives; the
//! bench player has no inventory for either.

use crate::Sim;
use crate::blocks::P;
use crate::level::flag;
use crate::placing::{Click, Ctx};
use crate::vibration::{Context, GameEvent};
use crate::world::Stack;
use rdk_core::data::StateId;
use rdk_core::nbt::Nbt;
use rdk_core::{Dir, Pos};

pub(crate) enum ItemUse {
    /// True when it counts as used (`consumesAction`); false for `PASS`, after which only the
    /// item's own `useOn` would run.
    Done(bool),
    /// Used, without a swing of the arm.
    Consume,
    /// `TRY_WITH_EMPTY_HAND`: goes on to `useWithoutItem`.
    TryEmptyHand,
}

/// The cauldron's `CauldronInteraction.Dispatcher`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cauldron {
    Empty,
    Water,
    Lava,
    PowderSnow,
}

fn is(held: Option<&Stack>, item: &str) -> bool {
    held.is_some_and(|h| h.item == item)
}

pub(crate) fn component(held: Option<&Stack>, key: &str) -> Option<Nbt> {
    let text = held?.components.as_deref()?;
    match rdk_core::nbt::from_snbt(text).ok()? {
        Nbt::Compound(mut m) => m.remove(key),
        _ => None,
    }
}

/// The contents are written as the potion's id or as `{potion: id}`.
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

fn without_component(st: &Stack, key: &str) -> Stack {
    edit_components(st, |m| {
        m.remove(key);
    })
}

/// `BannerPatternLayers.removeLast` on one of the stack.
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

/// No component left means no component text at all.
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
    /// A full stack with default components, as the bench player holds it.
    pub fn held(&self, item: &str) -> Stack {
        let item = if item.contains(':') { item.to_string() } else { format!("minecraft:{item}") };
        let max = self.p.data.item(&item).map_or(64, |i| i.max_stack);
        Stack { item, count: max, max, components: None }
    }

    pub(crate) fn held_tagged(&self, held: Option<&Stack>, tag: &str) -> bool {
        held.and_then(|h| self.p.data.item(&h.item)).is_some_and(|i| i.has_tag(tag))
    }

    pub(crate) fn held_block(&self, held: Option<&Stack>) -> Option<u32> {
        let i = self.p.data.item(&held?.item)?;
        self.p.data.block_index(i.block.as_deref()?)
    }

    /// `held` is `None` for an empty hand; `face` and `hit` are the face and point clicked, and
    /// `facing` is the way the player looks.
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
            "CandleBlock" if held.is_none() && lit && self.actor_may_build() => {
                self.extinguish(pos, s);
                self.player_event(GameEvent::BlockChange, pos, None);
                ItemUse::Done(true)
            }
            "CandleBlock" => ItemUse::TryEmptyHand,
            // Flint and steel and fire charges light the candle by their own `useOn`.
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
                // A hanging sign held under a ceiling sign, or against a wall sign's edge, is
                // placed by its item instead.
                let hanging = self
                    .held_block(held)
                    .is_some_and(|b| self.p.info(self.p.default_of(b)).is_a("CeilingHangingSignBlock"));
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
            // A head held over the top is placed on it by its item.
            "NoteBlock" => {
                if self.held_tagged(held, "minecraft:noteblock_top_instruments") && face == Dir::Up {
                    ItemUse::Done(false)
                } else {
                    ItemUse::TryEmptyHand
                }
            }
            "PumpkinBlock" => self.carve_pumpkin(pos, held, face, facing),
            // A block item that can be placed against the ore goes on to be placed.
            "RedStoneOreBlock" => {
                self.redstone_ore_interact(s, pos);
                let places = self.held_block(held).is_some() && self.can_place_against(pos, held, face, hit, facing);
                ItemUse::Done(!places)
            }
            // With glowstone only in the off hand, that hand's own use charges the anchor.
            "RespawnAnchorBlock" => {
                let charges = self.p.data.get(s, "charges").and_then(|c| c.parse::<u32>().ok()).unwrap_or(0);
                if is(held, "minecraft:glowstone") && charges < 4 {
                    self.respawn_anchor_charge(pos, s, Some(self.actor_source()));
                    self.hand_consume(1);
                    ItemUse::Done(true)
                } else if charges < 4 && !self.actor_off_hand() && is(self.actor_off_hand_item(), "minecraft:glowstone")
                {
                    ItemUse::Done(false)
                } else {
                    ItemUse::TryEmptyHand
                }
            }
            "ShelfBlock" => self.shelf_use(pos, s, held, face, hit),
            // Bone meal grows the bush by its own `useOn`.
            "SweetBerryBushBlock" => {
                let age = self.p.data.get(s, "age").and_then(|a| a.parse::<i32>().ok()).unwrap_or(0);
                if age != 3 && is(held, "minecraft:bone_meal") { ItemUse::Done(false) } else { ItemUse::TryEmptyHand }
            }
            "TntBlock" => {
                if !is(held, "minecraft:flint_and_steel") && !is(held, "minecraft:fire_charge") {
                    return ItemUse::TryEmptyHand;
                }
                // In adventure mode the item must be able to break the TNT.
                let lights = match (self.actor().filter(|&i| !self.may_build(i)), held) {
                    (Some(_), Some(h)) => self.adventure_allows(h, "minecraft:can_break", pos),
                    _ => true,
                };
                if lights && self.prime_tnt(pos, Some(self.actor_source())) {
                    if let (Some(i), Some(h)) = (self.actor(), held) {
                        self.award_used(i, &h.item);
                    }
                    self.set_block(pos, self.air(), flag::ALL | flag::IMMEDIATE);
                    // The sound's pitch.
                    self.random.next_float();
                    if is(held, "minecraft:flint_and_steel") {
                        self.hand_hurt(1);
                    } else {
                        // A fire charge's sound draws twice.
                        self.random.next_float();
                        self.hand_consume(1);
                    }
                } else if !self.tnt_explodes() {
                    return ItemUse::Done(false);
                }
                ItemUse::Done(true)
            }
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

    /// The interactions of `CauldronInteractions`, those by item tag first.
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
        // `fillBucket` and `emptyBucket`, whose game event has no source.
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
                let filled =
                    if kind == Cauldron::Water { "minecraft:water_bucket" } else { "minecraft:powder_snow_bucket" };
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
            // `bannerInteraction`.
            (Cauldron::Water, _) if banner => {
                let patterned =
                    matches!(component(held, "minecraft:banner_patterns"), Some(Nbt::List(l)) if !l.is_empty());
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

    fn lower_fill_level(&mut self, pos: Pos, s: StateId) {
        // `level` runs from 1, so its value index is one less.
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

    fn beehive_use(&mut self, pos: Pos, s: StateId, held: Option<&Stack>) -> ItemUse {
        let honey = self.p.data.get(s, "honey_level").and_then(|h| h.parse::<u32>().ok()).unwrap_or(0);
        let mut emptied = false;
        if honey >= 5 {
            if is(held, "minecraft:shears") {
                // The `harvest/beehive` loot table always gives three and draws nothing.
                self.pop_resource(pos, "minecraft:honeycomb", 3);
                self.hand_hurt(1);
                emptied = true;
                self.player_event(GameEvent::Shear, pos, None);
            } else if is(held, "minecraft:glass_bottle") {
                // The bottle is used up in creative too.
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
            // The bees near by get angry only while bees are inside, and before those come out.
            if matches!(self.be_tag(pos, "bees"), Some(Nbt::List(l)) if !l.is_empty()) {
                self.beehive_anger_nearby_bees(pos);
            }
            self.set_block(pos, reset, flag::ALL);
            self.release_bees(pos, s);
        } else {
            self.set_block(pos, reset, flag::ALL);
        }
        ItemUse::Done(true)
    }

    /// `s` is the hive's state before its honey was taken.
    pub(crate) fn release_bees(&mut self, pos: Pos, s: StateId) {
        self.beehive_empty(pos, s, self.actor(), crate::mob::kinds::BeeRelease::Emergency);
    }

    pub(crate) fn smokey_pos(&self, pos: Pos) -> bool {
        // `SHAPE_VIRTUAL_POST`.
        let post = [0.375, 0.0, 0.375, 0.625, 1.0, 0.625];
        let lit_campfire =
            |s: StateId| self.p.info(s).has_tag("minecraft:campfires") && self.p.data.get(s, "lit") == Some("true");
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

    fn cake_use(&mut self, pos: Pos, s: StateId, held: Option<&Stack>) -> ItemUse {
        let bites = self.p.data.get(s, "bites").and_then(|b| b.parse::<u32>().ok()).unwrap_or(0);
        let candle = self.held_block(held).filter(|&b| self.p.info(self.p.default_of(b)).is_a("CandleBlock"));
        let (true, 0, Some(candle)) = (self.held_tagged(held, "minecraft:candles"), bites, candle) else {
            return ItemUse::TryEmptyHand;
        };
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
            // `douse` sends its game event before the fire goes out.
            self.player_event(GameEvent::BlockChange, pos, None);
            self.set_block(pos, self.p.data.with(s, "lit", "false"), flag::ALL);
            self.hand_hurt(1);
            return ItemUse::Done(true);
        }
        ItemUse::TryEmptyHand
    }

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
        self.hand_consume(1);
        self.put_in_slot(pos, slot, Some(&Stack { count: 1, ..h.clone() }));
        self.set_be_tag(pos, "last_interacted_slot", Some(Nbt::Int(slot)));
        let n = self.p.data.with(s, &format!("slot_{slot}_occupied"), "true");
        self.set_block(pos, n, flag::ALL);
        self.game_event_at(GameEvent::BlockChange, pos, Context::state(n));
        ItemUse::Done(true)
    }

    /// Reads the block entity's saved `Items`.
    pub(crate) fn slot_item(&self, pos: Pos, slot: i32) -> Option<Nbt> {
        match self.be_tag(pos, "Items") {
            Some(Nbt::List(l)) => {
                l.into_iter().find(|it| matches!(it, Nbt::Compound(m) if slot_of(m.get("Slot")) == Some(slot)))
            }
            _ => None,
        }
    }

    /// Returns whether a stack was there.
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

    /// `SelectableSlotContainer.getHitSlot`; `None` when the click is not on the block's front.
    pub(crate) fn hit_slot(
        &self,
        s: StateId,
        face: Dir,
        hit: [f64; 3],
        pos: Pos,
        rows: i32,
        columns: i32,
    ) -> Option<i32> {
        let facing = self.p.dir(s, P::Facing);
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
        self.block_entity_changed(pos);
        self.player_event(GameEvent::BlockChange, pos, None);
        ItemUse::Done(true)
    }

    fn pot_plant(&mut self, pos: Pos, s: StateId, held: Option<&Stack>) -> ItemUse {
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
        if self.bes.get(pos).is_some() {
            let by = self.actor_source();
            self.lectern_place_book(pos, s, h, Some(by));
            self.hand_consume(1);
        }
        ItemUse::Done(true)
    }

    fn carve_pumpkin(&mut self, pos: Pos, held: Option<&Stack>, face: Dir, facing: Dir) -> ItemUse {
        if !is(held, "minecraft:shears") {
            return ItemUse::TryEmptyHand;
        }
        // A player looking straight up or down has the yaw 0, south.
        let looking = if facing.is_horizontal() { facing } else { Dir::South };
        let dir = if face.axis() == rdk_core::Axis::Y { looking.opposite() } else { face };
        let v = Pos::new(0, 0, 0).offset(dir);
        let at = [pos.x as f64 + 0.5 + v.x as f64 * 0.65, pos.y as f64 + 0.1, pos.z as f64 + 0.5 + v.z as f64 * 0.65];
        // The `carve/pumpkin` loot table always gives four seeds and draws nothing.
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

    fn statue_next_pose(&mut self, pos: Pos, s: StateId) {
        let poses = ["standing", "sitting", "running", "star"];
        let now = self.p.data.get(s, "copper_golem_pose").unwrap_or("standing");
        let i = poses.iter().position(|p| *p == now).unwrap_or(0);
        let next = self.p.data.with(s, "copper_golem_pose", poses[(i + 1) % poses.len()]);
        self.set_block(pos, next, flag::ALL);
        self.player_event(GameEvent::BlockChange, pos, None);
    }

    /// Honeycomb waxes the statue by its own `useOn`.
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
            self.hand_hurt(1);
            self.statue_to_copper_golem(pos, s);
            return ItemUse::Done(true);
        }
        ItemUse::Done(false)
    }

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
        // The items whose `USE_EFFECTS` make no vibration are the spears.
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

    fn can_place_against(&self, pos: Pos, held: Option<&Stack>, face: Dir, hit: [f64; 3], facing: Dir) -> bool {
        let item = held.map(|h| h.item.clone()).unwrap_or_default();
        let click = Click {
            clicked: pos,
            face,
            hit,
            look: facing,
            pitch: 0.0,
            sneak: self.actor_sneaks(),
            supported: true,
            rot: self.actor_rotation(),
        };
        let probe = Ctx { click, pos, replace_clicked: true, item: item.clone(), directional: None };
        if self.replaceable_by(self.get(pos), &probe) {
            return true;
        }
        let at = pos.offset(face);
        let ctx = Ctx { click, pos: at, replace_clicked: false, item, directional: None };
        self.replaceable_by(self.get(at), &ctx)
    }
}

pub(crate) fn stack_to_nbt(st: &Stack) -> Nbt {
    let mut m = std::collections::HashMap::new();
    m.insert("id".to_string(), Nbt::String(st.item.clone()));
    m.insert("count".to_string(), Nbt::Int(st.count as i32));
    if let Some(c) = st.components.as_deref().and_then(|c| rdk_core::nbt::from_snbt(c).ok()) {
        m.insert("components".to_string(), c);
    }
    Nbt::Compound(m)
}

/// `ItemStackTemplate.CODEC`, for a stack inside a component, leaves out a count of 1.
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

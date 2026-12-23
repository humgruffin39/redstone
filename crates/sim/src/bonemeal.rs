//! Bone meal: `BoneMealItem.growCrop` and `growWaterPlant`, used by a player on a block or fired
//! from a dispenser, and each `BonemealableBlock`'s `isValidBonemealTarget`, `isBonemealSuccess`
//! and `performBonemeal`. Every draw is the level's generator, in the game's order.

use crate::Sim;
use crate::explosion::shuffle;
use crate::level::flag;
use crate::tree::at;
use crate::vibration::{Context, GameEvent};
use rdk_core::data::StateId;
use rdk_core::{Dir, Pos};
use serde_json::Value;

/// The block classes that declare their own bone meal methods, as the game's sources have them.
const CLASSES: &[&str] = &[
    "AzaleaBlock",
    "BambooSaplingBlock",
    "BambooStalkBlock",
    "BigDripleafBlock",
    "BigDripleafStemBlock",
    "BonemealableFeaturePlacerBlock",
    "BushBlock",
    "CaveVinesBlock",
    "CaveVinesPlantBlock",
    "CocoaBlock",
    "CropBlock",
    "FireflyBushBlock",
    "FlowerBedBlock",
    "GlowLichenBlock",
    "GrassBlock",
    "GrowingPlantBodyBlock",
    "GrowingPlantHeadBlock",
    "HangingMossBlock",
    "MangroveLeavesBlock",
    "MangrovePropaguleBlock",
    "MossyCarpetBlock",
    "MushroomBlock",
    "NetherFungusBlock",
    "NetherrackBlock",
    "NyliumBlock",
    "PitcherCropBlock",
    "RootedDirtBlock",
    "SaplingBlock",
    "SeaPickleBlock",
    "SeagrassBlock",
    "ShelfMushroomBlock",
    "ShortDryGrassBlock",
    "SmallDripleafBlock",
    "StemBlock",
    "SweetBerryBushBlock",
    "TallDryGrassBlock",
    "TallFlowerBlock",
    "TallGrassBlock",
];

impl Sim {
    /// `BoneMealItem.useOn` for the player: the block grows, or else water in front of a sturdy
    /// face grows plants. Whether the bone meal is used.
    pub(crate) fn bone_meal_use_on(&mut self, pos: Pos, face: Dir) -> bool {
        let used = self.grow_crop(pos) || self.sturdy_at(pos, face) && self.grow_water_plant(pos.offset(face), Some(face));
        if used {
            // `player.causeUseVibration(itemStack, ITEM_INTERACT_FINISH)`, at the player's feet.
            match self.actor() {
                Some(i) => {
                    let at = self.entities[i].pos;
                    self.game_event(GameEvent::ItemInteractFinish, at, Context::of(Some(self.actor_source()), None));
                }
                None => self.note(pos, "the vibration from using bone meal comes from the player, who stands nowhere here"),
            }
        }
        used
    }

    /// `BoneMealItem.growCrop`: whether the block takes bone meal, which is then used up.
    pub(crate) fn grow_crop(&mut self, pos: Pos) -> bool {
        let s = self.get(pos);
        let Some(class) = self.bonemeal_class(s) else { return false };
        if !self.bonemeal_valid(class, pos, s) {
            return false;
        }
        if self.bonemeal_success(class, pos, s) {
            self.perform_bonemeal(class, pos, s);
        }
        true
    }

    /// The class whose bone meal methods the block runs.
    fn bonemeal_class(&self, s: StateId) -> Option<&'static str> {
        let info = self.p.info(s);
        info.classes.iter().find_map(|c| CLASSES.iter().copied().find(|k| k == c))
    }

    fn int_prop(&self, s: StateId, k: &str) -> i32 {
        self.p.data.get(s, k).and_then(|v| v.parse().ok()).unwrap_or(0)
    }

    fn field(&self, s: StateId, k: &str) -> Option<String> {
        self.p.info(s).fields.get(k).and_then(Value::as_str).map(str::to_string)
    }

    /// `isValidBonemealTarget`.
    fn bonemeal_valid(&mut self, class: &str, pos: Pos, s: StateId) -> bool {
        let air = |sim: &Sim, p: Pos| sim.is_air(sim.get(p));
        match class {
            "CropBlock" => self.age(s) < self.max_age(s),
            "StemBlock" => self.age(s) != 7,
            "PitcherCropBlock" => self.pitcher_lower(pos, s).is_some_and(|(lp, ls)| self.pitcher_can_grow(lp, ls, self.age(ls) + 1)),
            "SweetBerryBushBlock" => self.age(s) < 3,
            "CocoaBlock" => self.age(s) < 2,
            "ShelfMushroomBlock" => self.age(s) < 1,
            "CaveVinesBlock" | "CaveVinesPlantBlock" => self.p.data.get(s, "berries") != Some("true"),
            "GrowingPlantHeadBlock" => {
                let to = pos.offset(self.grow_dir(s));
                self.can_grow_into(s, self.get(to)) && self.inside(to)
            }
            "GrowingPlantBodyBlock" => match self.plant_head_of(pos, s) {
                Some((head, hs)) => {
                    let to = head.offset(self.grow_dir(hs));
                    self.can_grow_into(hs, self.get(to)) && self.inside(to)
                }
                None => false,
            },
            "BambooSaplingBlock" => air(self, pos.above()) && self.inside(pos.above()),
            "BambooStalkBlock" => {
                let above = self.bamboo_height_above(pos);
                let below = self.bamboo_height_below(pos);
                let to = pos.offset_n(Dir::Up, above + 1);
                above + below + 1 < 16
                    && self.p.data.get(self.get(pos.offset_n(Dir::Up, above)), "stage") != Some("1")
                    && self.inside(to)
                    && air(self, to)
            }
            "BigDripleafBlock" => self.dripleaf_can_grow_into(pos.above()),
            "BigDripleafStemBlock" => self.dripleaf_stem_head(pos, s).is_some_and(|h| self.dripleaf_can_grow_into(h.above())),
            "SmallDripleafBlock" => self.small_dripleaf_whole(pos, s),
            "TallFlowerBlock" | "FlowerBedBlock" | "ShortDryGrassBlock" => true,
            "SeaPickleBlock" => {
                self.p.data.get(s, "waterlogged") == Some("true")
                    && self.p.info(self.get(pos.below())).has_tag("minecraft:coral_blocks")
            }
            "SeagrassBlock" => self.is_id(self.get(pos.above()), "minecraft:water"),
            "TallGrassBlock" => {
                let grown = self.tall_grass_grown(s);
                grown.is_some_and(|g| self.can_survive(g, pos)) && air(self, pos.above()) && self.inside(pos.above())
            }
            "BushBlock" | "FireflyBushBlock" => self.spreadable_neighbour(&Dir::HORIZONTAL, pos, s).is_some(),
            "TallDryGrassBlock" => match self.default_by_id("minecraft:short_dry_grass") {
                Some(g) => self.spreadable_neighbour(&Dir::HORIZONTAL, pos, g).is_some(),
                None => false,
            },
            "HangingMossBlock" => {
                let to = self.hanging_moss_tip(pos, s).below();
                air(self, to) && self.inside(to)
            }
            "MossyCarpetBlock" => self.p.data.get(s, "bottom") == Some("true") && self.carpet_topper(pos, false).is_some(),
            "GlowLichenBlock" => Dir::ALL.iter().any(|&from| Dir::ALL.iter().any(|&d| self.lichen_target(s, pos, from, d).is_some())),
            "GrassBlock" | "NyliumBlock" => air(self, pos.above()) && self.inside(pos.above()),
            "NetherrackBlock" => {
                self.p.data.state(self.get(pos.above())).skylight
                    && !self.find_blocks_in(at(pos, -1, -1, -1), at(pos, 1, 1, 1), |b| self.p.info(b).has_tag("minecraft:nylium")).is_empty()
            }
            "RootedDirtBlock" => air(self, pos.below()) && self.inside(pos.below()),
            "BonemealableFeaturePlacerBlock" => air(self, pos.above()),
            "AzaleaBlock" => {
                let min = self.tree_minimum_height("azalea");
                self.inside(pos.offset_n(Dir::Up, min + 2)) && self.fluid_at(pos.above()).is_none()
            }
            "MangroveLeavesBlock" => air(self, pos.below()),
            "MangrovePropaguleBlock" => self.p.data.get(s, "hanging") != Some("true") || self.age(s) != 4,
            "SaplingBlock" => {
                let Some(grower) = self.field(s, "treeGrower") else { return false };
                self.tree_can_grow(&grower, s, pos) && self.inside(pos.offset_n(Dir::Up, self.tree_minimum_height(&grower)))
            }
            "MushroomBlock" => {
                let feature = self.field(s, "feature").and_then(|k| self.p.data.features.get(&k).cloned());
                let kind = feature.as_ref().and_then(|f| f.get("type")).and_then(Value::as_str);
                if !matches!(kind, Some("minecraft:huge_brown_mushroom" | "minecraft:huge_red_mushroom")) {
                    return false;
                }
                let radius = feature.as_ref().and_then(|f| f.get("foliage_radius")).and_then(Value::as_i64).unwrap_or(2) as i32;
                self.inside(pos.offset_n(Dir::Up, 4 + radius))
            }
            "NetherFungusBlock" => {
                let required = self.field(s, "requiredBlock").unwrap_or_default();
                self.p.info(self.get(pos.below())).id == required && self.inside(pos.above())
            }
            _ => false,
        }
    }

    /// `isBonemealSuccess`: saplings, azaleas, mushrooms and fungi draw for it.
    fn bonemeal_success(&mut self, class: &str, pos: Pos, s: StateId) -> bool {
        match class {
            "MangrovePropaguleBlock" if self.p.data.get(s, "hanging") == Some("true") => self.age(s) != 4,
            "AzaleaBlock" | "SaplingBlock" | "MangrovePropaguleBlock" => {
                self.chance(pos, "whether bone meal grows a tree is drawn by chance");
                (self.random.next_float() as f64) < 0.45
            }
            "MushroomBlock" | "NetherFungusBlock" => {
                self.chance(pos, "whether bone meal grows a huge mushroom or fungus is drawn by chance");
                (self.random.next_float() as f64) < 0.4
            }
            _ => true,
        }
    }

    /// `performBonemeal`.
    fn perform_bonemeal(&mut self, class: &str, pos: Pos, s: StateId) {
        let fl = flag::CLIENTS;
        match class {
            "CropBlock" => {
                // `getBonemealAgeIncrease`: `Mth.nextInt(random, 2, 5)`, a third of it for
                // beetroots, and 1 with no draw for torchflowers.
                let torchflower = self.p.info(s).is_a("TorchflowerCropBlock");
                let beetroot = self.p.info(s).is_a("BeetrootBlock");
                let inc = if torchflower {
                    1
                } else {
                    self.chance(pos, "how far bone meal grows a crop is drawn by chance");
                    let n = self.random.next_int(4) + 2;
                    if beetroot { n / 3 } else { n }
                };
                let age = self.max_age(s).min(self.age(s) + inc);
                let b = self.block(s);
                self.set_block(pos, self.with_age(self.p.default_of(b), age), fl);
            }
            "StemBlock" => {
                self.chance(pos, "how far bone meal grows a stem is drawn by chance");
                let age = (self.age(s) + self.random.next_int(4) + 2).min(7);
                let new = self.with_age(s, age);
                self.set_block(pos, new, fl);
                if age == 7 {
                    self.stem_grow(new, pos);
                }
            }
            "PitcherCropBlock" => {
                if let Some((lp, ls)) = self.pitcher_lower(pos, s) {
                    self.pitcher_grow(ls, lp, 1);
                }
            }
            "SweetBerryBushBlock" | "CocoaBlock" | "ShelfMushroomBlock" => {
                let max = if class == "SweetBerryBushBlock" { 3 } else { i32::MAX };
                self.set_block(pos, self.with_age(s, (self.age(s) + 1).min(max)), fl);
            }
            "CaveVinesBlock" | "CaveVinesPlantBlock" => self.set_block_bool(pos, s, "berries", fl),
            "GrowingPlantHeadBlock" => self.grow_plant_head(pos, s),
            "GrowingPlantBodyBlock" => {
                if let Some((head, hs)) = self.plant_head_of(pos, s) {
                    self.grow_plant_head(head, hs);
                }
            }
            "BambooSaplingBlock" => {
                if let Some(b) = self.default_by_id("minecraft:bamboo") {
                    self.set_block(pos.above(), self.with_prop(b, "leaves", "small"), flag::ALL);
                }
            }
            "BambooStalkBlock" => {
                let above = self.bamboo_height_above(pos);
                let total = above + self.bamboo_height_below(pos) + 1;
                self.chance(pos, "how much bone meal grows bamboo is drawn by chance");
                let n = 1 + self.random.next_int(2);
                for i in 0..n {
                    let top = pos.offset_n(Dir::Up, above + i);
                    let ts = self.get(top);
                    let to = top.above();
                    if total + i >= 16 || self.p.data.get(ts, "stage") == Some("1") || !self.is_air(self.get(to)) || !self.inside(to) {
                        return;
                    }
                    self.bamboo_grow(ts, top, total + i);
                }
            }
            "BigDripleafBlock" => {
                let above = pos.above();
                if self.dripleaf_can_grow_into(above) {
                    let facing = self.p.data.get(s, "facing").unwrap_or("north").to_string();
                    let wet = self.p.data.get(s, "waterlogged") == Some("true");
                    self.dripleaf_place(pos, "minecraft:big_dripleaf_stem", wet, &facing);
                    let wet = self.water_source_at(above);
                    self.dripleaf_place(above, "minecraft:big_dripleaf", wet, &facing);
                }
            }
            "BigDripleafStemBlock" => {
                if let Some(head) = self.dripleaf_stem_head(pos, s) {
                    let facing = self.p.data.get(s, "facing").unwrap_or("north").to_string();
                    let wet = self.water_source_at(head);
                    self.dripleaf_place(head, "minecraft:big_dripleaf_stem", wet, &facing);
                    let wet = self.water_source_at(head.above());
                    self.dripleaf_place(head.above(), "minecraft:big_dripleaf", wet, &facing);
                }
            }
            "SmallDripleafBlock" => self.small_dripleaf_bonemeal(pos, s),
            "SeaPickleBlock" => self.sea_pickle_bonemeal(pos, s),
            "SeagrassBlock" => {
                if let Some(tall) = self.default_by_id("minecraft:tall_seagrass") {
                    let lower = self.with_prop(tall, "half", "lower");
                    self.set_block(pos, lower, fl);
                    self.set_block(pos.above(), self.with_prop(tall, "half", "upper"), fl);
                }
            }
            "TallGrassBlock" => {
                if let Some(g) = self.tall_grass_grown(s) {
                    self.double_plant_place_at(g, pos, fl);
                }
            }
            "TallFlowerBlock" => self.pop_own_item(pos, s),
            "FlowerBedBlock" => {
                let amount = self.int_prop(s, "flower_amount");
                if amount < 4 {
                    self.set_block(pos, self.with_prop(s, "flower_amount", &(amount + 1).to_string()), fl);
                } else {
                    self.pop_own_item(pos, s);
                }
            }
            "BushBlock" | "FireflyBushBlock" | "TallDryGrassBlock" => {
                let place = if class == "TallDryGrassBlock" { self.default_by_id("minecraft:short_dry_grass") } else { Some(s) };
                let Some(place) = place else { return };
                let new = if class == "TallDryGrassBlock" { place } else { self.p.default_of(self.block(s)) };
                let mut dirs = Dir::HORIZONTAL;
                self.chance(pos, "where bone meal spreads a plant is drawn by chance");
                shuffle(&mut dirs, &mut self.random);
                if let Some(to) = self.spreadable_neighbour(&dirs, pos, place) {
                    self.set_block(to, new, flag::ALL);
                }
            }
            "ShortDryGrassBlock" => {
                if let Some(tall) = self.default_by_id("minecraft:tall_dry_grass") {
                    self.set_block(pos, tall, flag::ALL);
                }
            }
            "HangingMossBlock" => {
                let to = self.hanging_moss_tip(pos, s).below();
                if self.is_air(self.get(to)) {
                    self.set_block(to, self.with_prop(s, "tip", "true"), flag::ALL);
                }
            }
            "MossyCarpetBlock" => {
                if let Some(top) = self.carpet_topper(pos, false) {
                    self.set_block(pos.above(), top, flag::ALL);
                }
            }
            "GlowLichenBlock" => {
                self.chance(pos, "where bone meal spreads glow lichen is drawn by chance");
                self.lichen_spread(pos, s);
            }
            "GrassBlock" => self.grass_bonemeal(pos, s),
            "NyliumBlock" => {
                if self.inside(pos.above()) {
                    self.chance(pos, "what bone meal grows on nylium is drawn by chance");
                    self.place_feature(&Value::String("minecraft:nylium_bonemeal".into()), pos.above());
                }
            }
            "NetherrackBlock" => {
                let found = self.find_blocks_in(at(pos, -1, -1, -1), at(pos, 1, 1, 1), |b| self.p.info(b).has_tag("minecraft:nylium"));
                let ids: Vec<String> = found.iter().map(|&p| self.p.info(self.get(p)).id.clone()).collect();
                let blue = ids.iter().any(|i| i == "minecraft:warped_nylium");
                let red = ids.iter().any(|i| i == "minecraft:crimson_nylium");
                let pick = if blue && red {
                    self.chance(pos, "which nylium bone meal spreads to netherrack is drawn by chance");
                    if self.random.next_bool() { "minecraft:warped_nylium" } else { "minecraft:crimson_nylium" }
                } else if blue {
                    "minecraft:warped_nylium"
                } else if red {
                    "minecraft:crimson_nylium"
                } else {
                    return;
                };
                if let Some(n) = self.default_by_id(pick) {
                    self.set_block(pos, n, flag::ALL);
                }
            }
            "RootedDirtBlock" => {
                if let Some(r) = self.default_by_id("minecraft:hanging_roots") {
                    self.set_block(pos.below(), r, flag::ALL);
                }
            }
            "BonemealableFeaturePlacerBlock" => {
                if let Some(f) = self.field(s, "feature") {
                    self.chance(pos, "the patch bone meal grows is drawn by chance");
                    self.place_feature(&Value::String(f), pos.above());
                }
            }
            "AzaleaBlock" => {
                self.grow_tree("azalea", s, pos);
            }
            "MangroveLeavesBlock" => {
                if let Some(p) = self.default_by_id("minecraft:mangrove_propagule") {
                    let p = self.with_prop(self.with_prop(p, "hanging", "true"), "age", "0");
                    self.set_block(pos.below(), p, fl);
                }
            }
            "MangrovePropaguleBlock" if self.p.data.get(s, "hanging") == Some("true") && self.age(s) != 4 => {
                self.set_block(pos, self.with_age(s, self.age(s) + 1), fl);
            }
            "SaplingBlock" | "MangrovePropaguleBlock" => self.advance_tree(s, pos),
            "MushroomBlock" => {
                let Some(f) = self.field(s, "feature") else { return };
                self.chance(pos, "the huge mushroom bone meal grows is drawn by chance");
                self.remove_block(pos, false);
                if !self.place_feature(&Value::String(f), pos) {
                    self.set_block(pos, s, flag::ALL);
                }
            }
            "NetherFungusBlock" => {
                if let Some(f) = self.field(s, "feature") {
                    self.chance(pos, "the huge fungus bone meal grows is drawn by chance");
                    self.place_feature(&Value::String(f), pos);
                }
            }
            _ => {}
        }
    }

    fn set_block_bool(&mut self, pos: Pos, s: StateId, k: &str, fl: u32) {
        self.set_block(pos, self.with_prop(s, k, "true"), fl);
    }

    /// `Block.popResource` of the block's own item.
    fn pop_own_item(&mut self, pos: Pos, s: StateId) {
        let item = self.p.info(s).item.clone();
        if !item.is_empty() && item != "minecraft:air" {
            self.pop_resource(pos, &item, 1);
        }
    }

    // Growing plants.

    fn grow_dir(&self, head: StateId) -> Dir {
        self.field(head, "growthDirection").and_then(|d| Dir::parse(&d)).unwrap_or(Dir::Up)
    }

    /// `canGrowInto`: water for kelp, air for the vines.
    fn can_grow_into(&self, head: StateId, s: StateId) -> bool {
        if self.p.info(head).is_a("KelpBlock") { self.is_id(s, "minecraft:water") } else { self.is_air(s) }
    }

    /// `GrowingPlantBodyBlock.getHeadPos`: along the body to the head that ends it.
    fn plant_head_of(&self, pos: Pos, body: StateId) -> Option<(Pos, StateId)> {
        let head_id = self.p.info(body).id.trim_end_matches("_plant").to_string();
        let head_block = self.p.data.block_index(&head_id)?;
        let dir = self.grow_dir(self.p.default_of(head_block));
        let me = self.block(body);
        let mut p = pos;
        loop {
            p = p.offset(dir);
            let s = self.get(p);
            if !self.is(s, me) {
                return self.is(s, head_block).then_some((p, s));
            }
        }
    }

    /// `GrowingPlantHeadBlock.performBonemeal`.
    fn grow_plant_head(&mut self, pos: Pos, s: StateId) {
        let dir = self.grow_dir(s);
        let mut to = pos.offset(dir);
        let mut age = (self.age(s) + 1).min(25);
        // `getBlocksToGrowWhenBonemealed`: one for kelp and cave vines; for the nether vines, a
        // count of `nextDouble` draws each under a chance 0.826 times the last.
        let info = self.p.info(s);
        let n = if info.is_a("WeepingVinesBlock") || info.is_a("TwistingVinesBlock") {
            self.chance(pos, "how far bone meal grows nether vines is drawn by chance");
            let mut chance = 1.0f64;
            let mut count = 0;
            while self.random.next_double() < chance {
                chance *= 0.826;
                count += 1;
            }
            count
        } else {
            1
        };
        let mut i = 0;
        while i < n && self.can_grow_into(s, self.get(to)) && self.inside(to) {
            self.set_block(to, self.with_age(s, age), flag::ALL);
            to = to.offset(dir);
            age = (age + 1).min(25);
            i += 1;
        }
    }

    /// `HangingMossBlock.getTip`: the lowest moss of the column.
    fn hanging_moss_tip(&self, pos: Pos, s: StateId) -> Pos {
        let me = self.block(s);
        let mut p = pos;
        loop {
            p = p.below();
            if !self.is(self.get(p), me) {
                return p.above();
            }
        }
    }

    /// `BambooStalkBlock.getHeightAboveUpToMax`.
    fn bamboo_height_above(&self, pos: Pos) -> i32 {
        let this = self.p.data.block_index("minecraft:bamboo");
        let mut h = 0;
        while h < 16 && this.is_some_and(|b| self.is(self.get(pos.offset_n(Dir::Up, h + 1)), b)) {
            h += 1;
        }
        h
    }

    // Pitcher crops.

    /// `PitcherCropBlock.getLowerHalf`.
    fn pitcher_lower(&self, pos: Pos, s: StateId) -> Option<(Pos, StateId)> {
        let lower = |st: StateId| self.is_id(st, "minecraft:pitcher_crop") && self.p.data.get(st, "half") == Some("lower");
        if lower(s) {
            return Some((pos, s));
        }
        let below = self.get(pos.below());
        lower(below).then_some((pos.below(), below))
    }

    /// `PitcherCropBlock.canGrow`: not grown, light 8, and room above once it is two blocks tall.
    pub(crate) fn pitcher_can_grow(&self, pos: Pos, s: StateId, new_age: i32) -> bool {
        self.age(s) < 4
            && self.raw_brightness(pos, 0) >= 8
            && self.inside(pos.above())
            && (new_age < 3 || {
                let above = self.get(pos.above());
                self.is_air(above) || self.is_id(above, "minecraft:pitcher_crop")
            })
    }

    // Dripleaves.

    /// `BigDripleafBlock.canGrowInto` and `canPlaceAt`.
    fn dripleaf_can_grow_into(&self, pos: Pos) -> bool {
        let s = self.get(pos);
        self.inside(pos) && (self.is_air(s) || self.is_id(s, "minecraft:water") || self.is_id(s, "minecraft:small_dripleaf"))
    }

    /// `BlockUtil.getTopConnectedBlock` up the stem to a big dripleaf.
    fn dripleaf_stem_head(&self, pos: Pos, s: StateId) -> Option<Pos> {
        let me = self.block(s);
        let mut p = pos;
        loop {
            p = p.above();
            let st = self.get(p);
            if !self.is(st, me) {
                return self.is_id(st, "minecraft:big_dripleaf").then_some(p);
            }
        }
    }

    /// `BigDripleafBlock.place` and `BigDripleafStemBlock.place`.
    fn dripleaf_place(&mut self, pos: Pos, id: &str, wet: bool, facing: &str) {
        let Some(d) = self.default_by_id(id) else { return };
        let s = self.with_prop(self.set_bool(d, "waterlogged", wet), "facing", facing);
        self.set_block(pos, s, flag::ALL);
    }

    /// `SmallDripleafBlock.hasOtherHalf`.
    fn small_dripleaf_whole(&self, pos: Pos, s: StateId) -> bool {
        let lower = self.p.data.get(s, "half") == Some("lower");
        let other = self.get(if lower { pos.above() } else { pos.below() });
        self.is(other, self.block(s)) && (self.p.data.get(other, "half") == Some("lower")) != lower
    }

    /// `SmallDripleafBlock.performBonemeal`: the upper half goes, and a big dripleaf of a drawn
    /// height grows from the lower. Half a plant does not grow.
    fn small_dripleaf_bonemeal(&mut self, pos: Pos, s: StateId) {
        if !self.small_dripleaf_whole(pos, s) {
            return;
        }
        if self.p.data.get(s, "half") != Some("lower") {
            let below = pos.below();
            self.small_dripleaf_bonemeal(below, self.get(below));
            return;
        }
        let above = pos.above();
        let left = self.fluid_left(above);
        self.set_block(above, left, flag::CLIENTS | flag::KNOWN_SHAPE);
        let facing = self.p.data.get(s, "facing").unwrap_or("north").to_string();
        // `BigDripleafBlock.placeWithRandomHeight`.
        self.chance(pos, "how tall bone meal grows a dripleaf is drawn by chance");
        let desired = self.random.next_int(4) + 2;
        let mut p = pos;
        let mut height = 0;
        while height < desired && self.dripleaf_can_grow_into(p) {
            height += 1;
            p = p.above();
        }
        let leaf_y = pos.y + height - 1;
        p = pos;
        while p.y < leaf_y {
            let wet = self.water_source_at(p);
            self.dripleaf_place(p, "minecraft:big_dripleaf_stem", wet, &facing);
            p = p.above();
        }
        let wet = self.water_source_at(p);
        self.dripleaf_place(p, "minecraft:big_dripleaf", wet, &facing);
    }

    // Sea plants.

    /// `SeaPickleBlock.performBonemeal`: pickles drawn on the coral in a diamond around it, and
    /// this one grown to four.
    fn sea_pickle_bonemeal(&mut self, pos: Pos, s: StateId) {
        self.chance(pos, "where bone meal grows sea pickles is drawn by chance");
        let mut z_span = 1;
        let mut z_offset = 0;
        let x_start = pos.x - 2;
        for (count, x) in (0..5).enumerate() {
            for z in 0..z_span {
                let end_y = 2 + pos.y - 1;
                for y in end_y - 2..end_y {
                    let p = Pos::new(x_start + x, y, pos.z - z_offset + z);
                    if p != pos && self.random.next_int(6) == 0 && self.is_id(self.get(p), "minecraft:water") {
                        let below = self.get(p.below());
                        if self.p.info(below).has_tag("minecraft:coral_blocks")
                            && let Some(pickle) = self.default_by_id("minecraft:sea_pickle")
                        {
                            let n = self.random.next_int(4) + 1;
                            self.set_block(p, self.with_prop(pickle, "pickles", &n.to_string()), flag::ALL);
                        }
                    }
                }
            }
            if count < 2 {
                z_span += 2;
                z_offset += 1;
            } else {
                z_span -= 2;
                z_offset -= 1;
            }
        }
        self.set_block(pos, self.with_prop(s, "pickles", "4"), flag::CLIENTS);
    }

    /// `BoneMealItem.growWaterPlant`: seagrass grown in full water at and around `pos`, by 128
    /// walks that spread further every 16.
    pub(crate) fn grow_water_plant(&mut self, pos: Pos, face: Option<Dir>) -> bool {
        if !self.is_id(self.get(pos), "minecraft:water") || !self.full_water_at(pos) {
            return false;
        }
        let Some(seagrass) = self.default_by_id("minecraft:seagrass") else { return false };
        let coral = self.biome_is(pos, "minecraft:produces_corals_from_bonemeal", "whether bone meal grows coral");
        self.chance(pos, "where bone meal grows seagrass is drawn by chance");
        'walks: for j in 0..128 {
            let mut t = pos;
            for _ in 0..j / 16 {
                let dx = self.random.next_int(3) - 1;
                let dy = (self.random.next_int(3) - 1) * self.random.next_int(3) / 2;
                let dz = self.random.next_int(3) - 1;
                t = at(t, dx, dy, dz);
                if self.full_collision_at(t) {
                    continue 'walks;
                }
            }
            let mut grow = seagrass;
            if coral {
                // RANDOM: `BuiltInRegistries.BLOCK.getRandomElementOf(tag, random)`:
                // `random.nextInt(size)` over the tag.
                if let Some(d) = face.filter(|d| j == 0 && d.is_horizontal()) {
                    grow = self.random_block_of("minecraft:wall_corals").unwrap_or(grow);
                    grow = self.with_prop(grow, "facing", d.name());
                } else if self.random.next_int(4) == 0 {
                    grow = self.random_block_of("minecraft:underwater_bonemeals").unwrap_or(grow);
                }
            }
            if self.p.info(grow).has_tag("minecraft:wall_corals") && self.p.data.get(grow, "facing").is_some() {
                let mut d = 0;
                while !self.can_survive(grow, t) && d < 4 {
                    // RANDOM: `Direction.Plane.HORIZONTAL.getRandomDirection(random)`: `random.nextInt(4)`.
                    let to = Dir::HORIZONTAL[self.random.next_int(4) as usize];
                    grow = self.with_prop(grow, "facing", to.name());
                    d += 1;
                }
            }
            if self.can_survive(grow, t) {
                let ts = self.get(t);
                if self.is_id(ts, "minecraft:water") && self.full_water_at(t) {
                    self.set_block(t, grow, flag::ALL);
                } else if self.is_id(ts, "minecraft:seagrass")
                    && self.is_id(self.get(t.above()), "minecraft:water")
                    && self.random.next_int(10) == 0
                {
                    self.perform_bonemeal("SeagrassBlock", t, ts);
                }
            }
        }
        true
    }

    /// `Registry.getRandomElementOf(tag, random)`, the block's default state: `None`, drawing
    /// nothing, for an empty tag.
    fn random_block_of(&mut self, tag: &str) -> Option<StateId> {
        // The tag's own order; data dumped before it was has the blocks', which is vanilla's too.
        let ids = self.p.data.registry_tag("minecraft:block", tag);
        let blocks: Vec<StateId> = if ids.is_empty() {
            self.p.data.blocks.iter().filter(|b| b.has_tag(tag)).map(|b| b.default_state).collect()
        } else {
            ids.iter().filter_map(|id| self.default_by_id(id)).collect()
        };
        (!blocks.is_empty()).then(|| blocks[self.random.next_int(blocks.len() as i32) as usize])
    }

    // Grass.

    /// `TallGrassBlock.getGrownBlock`: large fern from fern, else tall grass.
    fn tall_grass_grown(&self, s: StateId) -> Option<StateId> {
        let id = if self.is_id(s, "minecraft:fern") { "minecraft:large_fern" } else { "minecraft:tall_grass" };
        self.default_by_id(id)
    }

    /// `BonemealableBlock.getSpreadableNeighbourPos`: the first of `dirs` that is empty and where
    /// `place` would survive.
    fn spreadable_neighbour(&self, dirs: &[Dir], pos: Pos, place: StateId) -> Option<Pos> {
        dirs.iter().map(|&d| pos.offset(d)).find(|&n| self.is_air(self.get(n)) && self.can_survive(place, n))
    }

    /// `GrassBlock.performBonemeal`: 128 walks over the grass from above it, each taking a step
    /// for every 16 before it, growing grass, tall grass and flowers where they end.
    fn grass_bonemeal(&mut self, pos: Pos, s: StateId) {
        self.chance(pos, "what bone meal grows on grass is drawn by chance");
        let me = self.block(s);
        let above = pos.above();
        'walks: for attempt in 0..128 {
            let mut t = above;
            for _ in 0..attempt / 16 {
                let dx = self.random.next_int(3) - 1;
                let dy = (self.random.next_int(3) - 1) * self.random.next_int(3) / 2;
                let dz = self.random.next_int(3) - 1;
                t = at(t, dx, dy, dz);
                // `stopBonemealSpread`.
                if !self.is(self.get(t.below()), me) || self.full_collision_at(t) {
                    continue 'walks;
                }
            }
            if !self.grass_bonemeal_effect(t) {
                return;
            }
        }
    }

    /// `GrassBlock.placeBonemealEffect`. False where a flower would grow but the game data does
    /// not have the biome that says which, so the rest is left out.
    fn grass_bonemeal_effect(&mut self, t: Pos) -> bool {
        let ts = self.get(t);
        if self.is_id(ts, "minecraft:short_grass")
            && self.random.next_float() < 0.1
            && self.bonemeal_valid("TallGrassBlock", t, ts)
        {
            self.perform_bonemeal("TallGrassBlock", t, ts);
        }
        if self.is_air(ts) && self.inside(t) {
            if self.random.next_float() < 0.125 {
                let data = self.p.data.clone();
                let Some(biome) = data.biomes.get(&self.rules.biome_id) else {
                    self.note(
                        t,
                        "bone meal grows a flower here, which depends on the biome; the game data does not have it, so what grows from here on is left out",
                    );
                    return false;
                };
                let features = biome.get("bone_meal_features").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
                if !features.is_empty() {
                    // RANDOM: `Util.getRandom(features, random)`: `random.nextInt(size)`.
                    let f = &features[self.random.next_int(features.len() as i32) as usize];
                    self.place_feature(f, t);
                }
                return true;
            }
            // `VegetationPlacements.GRASS_BONEMEAL`: `grass` where only air is.
            if self.p.info(self.get(t)).has_tag("minecraft:air") {
                self.place_feature(&Value::String("minecraft:grass".into()), t);
            }
        }
        true
    }

    // Glow lichen.

    fn lichen_has(&self, s: StateId, d: Dir) -> bool {
        self.p.data.get(s, d.name()) == Some("true")
    }

    /// `MultifaceSpreader.getSpreadFromFaceTowardDirection` with the default config's
    /// `canSpreadInto`: the same block, the next one on the same plane, or round the corner.
    fn lichen_target(&self, s: StateId, pos: Pos, from: Dir, d: Dir) -> Option<(Pos, Dir)> {
        if d.axis() == from.axis() || !self.lichen_has(s, from) || self.lichen_has(s, d) {
            return None;
        }
        let base = self.p.default_of(self.block(s));
        [(pos, d), (pos.offset(d), from), (pos.offset(d).offset(from), d.opposite())].into_iter().find(|&(p, face)| {
            let ex = self.get(p);
            let room = self.is_air(ex)
                || self.is(ex, self.block(s))
                || self.is_id(ex, "minecraft:water") && self.fluid_at(p).is_some_and(|f| f.source);
            room && self.multiface_placement(base, ex, p, face).is_some()
        })
    }

    /// `MultifaceSpreader.spreadFromRandomFaceTowardRandomDirection`: the faces in a shuffled
    /// order, and for each, the directions shuffled, until one spreads.
    fn lichen_spread(&mut self, pos: Pos, s: StateId) {
        let base = self.p.default_of(self.block(s));
        let mut faces = Dir::ALL;
        shuffle(&mut faces, &mut self.random);
        for from in faces {
            if !self.lichen_has(s, from) {
                continue;
            }
            let mut dirs = Dir::ALL;
            shuffle(&mut dirs, &mut self.random);
            for d in dirs {
                if let Some((p, face)) = self.lichen_target(s, pos, from, d)
                    && let Some(new) = self.multiface_placement(base, self.get(p), p, face)
                    && self.set_block(p, new, flag::CLIENTS)
                {
                    return;
                }
            }
        }
    }

    // Trees.

    /// `TreeGrower.getMinimumHeight`: the base height of its shortest tree's trunk, else 0.
    fn tree_minimum_height(&self, grower: &str) -> i32 {
        let Some(g) = self.p.data.tree_growers.get(grower) else { return 0 };
        let f = self.p.data.features.get(&g.shortest_tree_type);
        f.filter(|f| f.get("type").and_then(Value::as_str) == Some("minecraft:tree"))
            .and_then(|f| f.get("trunk_placer")?.get("base_height")?.as_i64())
            .unwrap_or(0) as i32
    }

    /// `TreeGrower.canGrow`: a tree and a mega tree drawn; with only a mega tree, it needs its
    /// 2x2 of saplings.
    fn tree_can_grow(&mut self, grower: &str, s: StateId, pos: Pos) -> bool {
        let Some(g) = self.p.data.tree_growers.get(grower).cloned() else { return true };
        self.chance(pos, "whether a sapling takes bone meal is drawn by chance");
        let flowers = self.has_flowers(pos);
        let list = if flowers && !g.flower_trees.is_empty() { &g.flower_trees } else { &g.trees };
        let tree = crate::tree::pick(list.iter().map(|e| e.1), &mut self.random);
        let mega = crate::tree::pick(g.mega_trees.iter().map(|e| e.1), &mut self.random);
        if tree.is_none() && mega.is_some() { self.two_by_two(s, pos).is_some() } else { true }
    }
}

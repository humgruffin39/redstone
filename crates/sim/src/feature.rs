//! Features placed in a running world, as bone meal grows them on nylium, moss and grass and
//! from mushrooms and fungi: `PlacedFeature.place` through `FeaturePlacer`, and the configured
//! features it places, read from the game data's `worldgen/feature` registry. Trees are in
//! [`tree`](crate::tree). Every draw is the level's generator, in the game's order.

use crate::Sim;
use crate::jhash::PosSet;
use crate::level::flag;
use crate::tree::{Blocks, IntP, Pred, at, json_pred, pick};
use rdk_core::data::{StateId, flags};
use rdk_core::{Dir, Pos};
use serde_json::Value;

fn float(v: &Value, k: &str, default: f32) -> f32 {
    v.get(k).and_then(Value::as_f64).map_or(default, |x| x as f32)
}

fn int(v: &Value, k: &str, default: i32) -> i32 {
    v.get(k).and_then(Value::as_i64).map_or(default, |x| x as i32)
}

fn list(v: Option<&Value>) -> Vec<Value> {
    match v {
        Some(Value::Array(a)) => a.clone(),
        Some(x) => vec![x.clone()],
        None => Vec::new(),
    }
}

impl Sim {
    /// `Feature.place` of a configured feature: a name in the registry, or one written out.
    pub(crate) fn place_feature(&mut self, f: &Value, pos: Pos) -> bool {
        if let Value::String(key) = f {
            let Some(v) = self.p.data.features.get(key).cloned() else {
                self.note(pos, format!("places the feature {key}, which the game data does not have"));
                return false;
            };
            if v.get("type").and_then(Value::as_str) == Some("minecraft:tree") {
                return self.grow_feature(key, pos);
            }
            return self.place_feature(&v, pos);
        }
        let kind = f.get("type").and_then(Value::as_str).unwrap_or("");
        let placed = match kind {
            "minecraft:no_op" => Some(true),
            "minecraft:overlay" => {
                let mut any = false;
                for p in list(f.get("features")) {
                    any |= self.place_placed(&p, pos);
                }
                Some(any)
            }
            "minecraft:weighted_random_selector" => {
                let entries = list(f.get("features"));
                let weights = entries.iter().map(|e| int(e, "weight", 1));
                match pick(weights, &mut self.random) {
                    Some(i) => Some(entries[i].get("data").is_some_and(|d| self.place_placed(&d.clone(), pos))),
                    None => Some(false),
                }
            }
            // A tag in place of the list is not in the game data.
            "minecraft:simple_random_selector" => match list(f.get("features")).as_slice() {
                [] => None,
                [Value::String(tag)] if tag.starts_with('#') => None,
                entries => {
                    // RANDOM: `SimpleRandomSelectorFeature.place`: `random.nextInt(features.size())`.
                    let i = self.random.next_int(entries.len() as i32) as usize;
                    Some(self.place_placed(&entries[i], pos))
                }
            },
            "minecraft:simple_block" => self.simple_block(f, pos),
            "minecraft:block_column" => self.block_column(f, pos),
            "minecraft:vegetation_patch" => self.vegetation_patch(f, pos),
            "minecraft:huge_brown_mushroom" => self.huge_mushroom(f, false, pos),
            "minecraft:huge_red_mushroom" => self.huge_mushroom(f, true, pos),
            "minecraft:huge_fungus" => self.huge_fungus(f, pos),
            _ => None,
        };
        placed.unwrap_or_else(|| {
            self.note(pos, format!("places a feature of the kind {kind}, which the simulator does not copy"));
            false
        })
    }

    /// `PlacedFeature.place`, by `FeaturePlacer`: each modifier turns a position into some,
    /// depth first, and the feature is placed at each position the last one gives.
    pub(crate) fn place_placed(&mut self, placed: &Value, origin: Pos) -> bool {
        let Value::Object(m) = placed else {
            self.note(origin, "places a named placed feature, which the game data does not have");
            return false;
        };
        let feature = m.get("feature").cloned().unwrap_or(Value::Null);
        let placement = list(m.get("placement"));
        if placement.is_empty() {
            return self.place_feature(&feature, origin);
        }
        let mut any = false;
        let mut stack = vec![(origin, 0usize)];
        while let Some((pos, i)) = stack.pop() {
            let Some(out) = self.modify(&placement[i], pos) else {
                self.note(pos, "a placement rule the simulator does not copy");
                return any;
            };
            if i + 1 < placement.len() {
                stack.extend(out.into_iter().rev().map(|p| (p, i + 1)));
            } else {
                for p in out {
                    any |= self.place_feature(&feature, p);
                }
            }
        }
        any
    }

    /// `PlacementModifier.modify`.
    fn modify(&mut self, m: &Value, pos: Pos) -> Option<Vec<Pos>> {
        Some(match m.get("type")?.as_str()? {
            "minecraft:count" => {
                let n = IntP::parse(m.get("count")?)?.sample(&mut self.random);
                vec![pos; n.max(0) as usize]
            }
            "minecraft:offset" => {
                let (x, y, z) = (IntP::parse(m.get("x")?)?, IntP::parse(m.get("y")?)?, IntP::parse(m.get("z")?)?);
                let dx = x.sample(&mut self.random);
                let dy = y.sample(&mut self.random);
                let dz = z.sample(&mut self.random);
                vec![at(pos, dx, dy, dz)]
            }
            "minecraft:block_predicate_filter" => {
                let p = json_pred(m.get("predicate")?)?;
                if self.pred(&p, pos) { vec![pos] } else { Vec::new() }
            }
            "minecraft:environment_scan" => {
                let dir = Dir::parse(m.get("direction_of_search")?.as_str()?)?;
                let target = json_pred(m.get("target_condition")?)?;
                let allowed = match m.get("allowed_search_condition") {
                    Some(a) => json_pred(a)?,
                    None => Pred::True,
                };
                self.environment_scan(pos, dir, &target, &allowed, int(m, "max_steps", 0))
            }
            _ => return None,
        })
    }

    /// `EnvironmentScanPlacement.modify`.
    fn environment_scan(&self, origin: Pos, dir: Dir, target: &Pred, allowed: &Pred, max: i32) -> Vec<Pos> {
        let mut pos = origin;
        if !self.pred(allowed, pos) {
            return Vec::new();
        }
        for _ in 0..max {
            if self.pred(target, pos) {
                return vec![pos];
            }
            pos = pos.offset(dir);
            if !self.inside(pos) {
                return Vec::new();
            }
            if !self.pred(allowed, pos) {
                break;
            }
        }
        if self.pred(target, pos) { vec![pos] } else { Vec::new() }
    }

    /// `SimpleBlockFeature.place`.
    fn simple_block(&mut self, f: &Value, pos: Pos) -> Option<bool> {
        let provider = self.json_provider(f.get("to_place")?)?;
        let Some(s) = self.provide_optional(&provider, pos) else { return Some(false) };
        if !self.can_survive(s, pos) {
            return Some(false);
        }
        let info = self.p.info(s);
        if info.is_a("DoublePlantBlock") {
            let above = self.get(pos.above());
            let same_fluid = self.p.data.state(s).fluid == self.p.data.state(above).fluid;
            if !self.is_air(above) && (!same_fluid || !self.p.has_flag(above, flags::REPLACEABLE)) {
                return Some(false);
            }
            self.double_plant_place_at(s, pos, flag::CLIENTS);
        } else if info.is_a("MossyCarpetBlock") {
            self.mossy_carpet_place_at(pos, flag::CLIENTS);
        } else {
            self.set_block(pos, s, flag::CLIENTS);
        }
        if f.get("schedule_tick").and_then(Value::as_bool) == Some(true) {
            let b = self.block(self.get(pos));
            self.schedule(pos, b, 1, crate::ticks::priority::NORMAL);
        }
        Some(true)
    }

    /// `DoublePlantBlock.placeAt`: the lower half, then the upper, each taking the water there.
    pub(crate) fn double_plant_place_at(&mut self, s: StateId, pos: Pos, fl: u32) {
        let lower = self.copy_waterlogged_from(pos, self.p.data.with(s, "half", "lower"));
        self.set_block(pos, lower, fl);
        let upper = self.copy_waterlogged_from(pos.above(), self.p.data.with(s, "half", "upper"));
        self.set_block(pos.above(), upper, fl);
    }

    /// `MossyCarpetBlock.placeAt`: a pale moss carpet, and the one that grows on top of it with
    /// each side kept on a coin flip.
    fn mossy_carpet_place_at(&mut self, pos: Pos, fl: u32) {
        let Some(simple) = self.default_by_id("minecraft:pale_moss_carpet") else { return };
        let adjusted = self.mossy_carpet_state(simple, pos, true);
        self.set_block(pos, adjusted, fl);
        if let Some(top) = self.carpet_topper(pos, true) {
            self.set_block(pos.above(), top, fl);
            let bottom = self.mossy_carpet_state(adjusted, pos, true);
            self.set_block(pos, bottom, fl);
        }
    }

    /// `BlockColumnFeature.place`: the layers' heights, cut short where the column may not go,
    /// from the tip or the base.
    fn block_column(&mut self, f: &Value, origin: Pos) -> Option<bool> {
        let dir = Dir::parse(f.get("direction")?.as_str()?)?;
        let allowed = json_pred(f.get("allowed_placement")?)?;
        let tip_first = f.get("prioritize_tip")?.as_bool()?;
        let layers = f
            .get("layers")?
            .as_array()?
            .iter()
            .map(|l| Some((IntP::parse(l.get("height")?)?, self.json_provider(l.get("provider")?)?)))
            .collect::<Option<Vec<_>>>()?;
        let mut heights: Vec<i32> = layers.iter().map(|l| l.0.sample(&mut self.random)).collect();
        let total: i32 = heights.iter().sum();
        if total == 0 {
            return Some(false);
        }
        let mut next = origin.offset(dir);
        for y in 0..total {
            if !self.pred(&allowed, next) {
                // `truncate`.
                let mut remove = total - y;
                let order: Vec<usize> = if tip_first { (0..heights.len()).collect() } else { (0..heights.len()).rev().collect() };
                for i in order {
                    if remove <= 0 {
                        break;
                    }
                    let take = heights[i].min(remove);
                    remove -= take;
                    heights[i] -= take;
                }
                break;
            }
            next = next.offset(dir);
        }
        let mut place = origin;
        for (i, (_, provider)) in layers.iter().enumerate() {
            for _ in 0..heights[i] {
                let s = self.provide(provider, place);
                self.set_block(place, s, flag::CLIENTS);
                place = place.offset(dir);
            }
        }
        Some(true)
    }

    /// `VegetationPatchFeature.place`: a patch of ground replaced to a depth, then plants drawn
    /// on it, over the ground blocks in the order a `HashSet` keeps them.
    fn vegetation_patch(&mut self, f: &Value, origin: Pos) -> Option<bool> {
        let replaceable = Blocks::parse(f.get("replaceable")?)?;
        let ground = self.json_provider(f.get("ground_state")?)?;
        let vegetation = f.get("vegetation_feature")?.clone();
        let inward = if f.get("surface")?.as_str()? == "ceiling" { Dir::Up } else { Dir::Down };
        let outward = inward.opposite();
        let depth = IntP::parse(f.get("depth")?)?;
        let extra_bottom = float(f, "extra_bottom_block_chance", 0.0);
        let range = int(f, "vertical_range", 0);
        let vegetation_chance = float(f, "vegetation_chance", 0.0);
        let xz = IntP::parse(f.get("xz_radius")?)?;
        let extra_edge = float(f, "extra_edge_column_chance", 0.0);

        let xr = xz.sample(&mut self.random) + 1;
        let zr = xz.sample(&mut self.random) + 1;
        let mut surface = PosSet::new();
        for dx in -xr..=xr {
            let x_edge = dx == -xr || dx == xr;
            for dz in -zr..=zr {
                let z_edge = dz == -zr || dz == zr;
                let corner = x_edge && z_edge;
                let edge_not_corner = (x_edge || z_edge) && !corner;
                if corner || edge_not_corner && (extra_edge == 0.0 || self.random.next_float() > extra_edge) {
                    continue;
                }
                let mut pos = at(origin, dx, 0, dz);
                let mut n = 0;
                while self.is_air(self.get(pos)) && n < range {
                    pos = pos.offset(inward);
                    n += 1;
                }
                let mut n = 0;
                while !self.is_air(self.get(pos)) && n < range {
                    pos = pos.offset(outward);
                    n += 1;
                }
                let below = pos.offset(inward);
                if self.is_air(self.get(pos)) && self.sturdy_at(below, outward) {
                    let d = depth.sample(&mut self.random);
                    let extra = extra_bottom > 0.0 && self.random.next_float() < extra_bottom;
                    if self.place_ground(&replaceable, &ground, below, inward, d + extra as i32) {
                        surface.add(below);
                    }
                }
            }
        }
        for pos in surface.list() {
            if vegetation_chance > 0.0 && self.random.next_float() < vegetation_chance {
                self.place_placed(&vegetation, pos.offset(outward));
            }
        }
        Some(!surface.is_empty())
    }

    /// `VegetationPatchFeature.placeGround`: a block already of the ground's kind is passed over
    /// without moving on, as the game does.
    fn place_ground(&mut self, replaceable: &Blocks, ground: &crate::tree::Provider, start: Pos, inward: Dir, depth: i32) -> bool {
        let mut pos = start;
        for i in 0..depth {
            let s = self.provide(ground, pos);
            let below = self.get(pos);
            if self.block(s) != self.block(below) {
                if !self.in_blocks(replaceable, below) {
                    return i != 0;
                }
                self.set_block(pos, s, flag::CLIENTS);
                pos = pos.offset(inward);
            }
        }
        true
    }

    /// `AbstractHugeMushroomFeature.place`: the height, the room for it, the cap, then the stem.
    fn huge_mushroom(&mut self, f: &Value, red: bool, origin: Pos) -> Option<bool> {
        let cap = self.json_provider(f.get("cap_provider")?)?;
        let stem = self.json_provider(f.get("stem_provider")?)?;
        let radius = int(f, "foliage_radius", 2);
        let on = json_pred(f.get("can_place_on")?)?;
        let mut height = self.random.next_int(3) + 4;
        if self.random.next_int(12) == 0 {
            height *= 2;
        }
        // `isValidPosition`; the red cap's radius for the room it needs is worked out with a
        // tree height of -1, as the game passes, so only its stem's column is looked at.
        let y = origin.y;
        if y < self.min_y() + 1 || y + height + 1 > self.max_y() || !self.pred(&on, origin.below()) {
            return Some(false);
        }
        for dy in 0..=height {
            let r = if red || dy <= 3 { 0 } else { radius };
            for dx in -r..=r {
                for dz in -r..=r {
                    let s = self.get(at(origin, dx, dy, dz));
                    if !self.is_air(s) && !self.p.info(s).has_tag("minecraft:leaves") {
                        return Some(false);
                    }
                }
            }
        }
        let has = |sim: &Sim, s: StateId, keys: &[&str]| keys.iter().all(|k| sim.p.data.get(s, k).is_some());
        let set = |sim: &Sim, s: StateId, k: &str, v: bool| sim.p.data.with(s, k, if v { "true" } else { "false" });
        if red {
            let center = radius - 2;
            for dy in height - 3..=height {
                let r = if dy < height { radius } else { radius - 1 };
                for dx in -r..=r {
                    for dz in -r..=r {
                        let x_edge = dx == -r || dx == r;
                        let z_edge = dz == -r || dz == r;
                        if dy >= height || x_edge != z_edge {
                            let mut s = self.provide(&cap, origin);
                            if has(self, s, &["west", "east", "north", "south", "up"]) {
                                s = set(self, s, "up", dy >= height - 1);
                                s = set(self, s, "west", dx < -center);
                                s = set(self, s, "east", dx > center);
                                s = set(self, s, "north", dz < -center);
                                s = set(self, s, "south", dz > center);
                            }
                            self.place_mushroom_block(at(origin, dx, dy, dz), s);
                        }
                    }
                }
            }
        } else {
            for dx in -radius..=radius {
                for dz in -radius..=radius {
                    let (min_x, max_x, min_z, max_z) = (dx == -radius, dx == radius, dz == -radius, dz == radius);
                    let x_edge = min_x || max_x;
                    let z_edge = min_z || max_z;
                    if x_edge && z_edge {
                        continue;
                    }
                    let mut s = self.provide(&cap, origin);
                    if has(self, s, &["west", "east", "north", "south"]) {
                        s = set(self, s, "west", min_x || z_edge && dx == 1 - radius);
                        s = set(self, s, "east", max_x || z_edge && dx == radius - 1);
                        s = set(self, s, "north", min_z || x_edge && dz == 1 - radius);
                        s = set(self, s, "south", max_z || x_edge && dz == radius - 1);
                    }
                    self.place_mushroom_block(at(origin, dx, height, dz), s);
                }
            }
        }
        for dy in 0..height {
            let s = self.provide(&stem, origin);
            self.place_mushroom_block(at(origin, 0, dy, 0), s);
        }
        Some(true)
    }

    /// `AbstractHugeMushroomFeature.placeMushroomBlock`.
    fn place_mushroom_block(&mut self, pos: Pos, s: StateId) {
        let now = self.get(pos);
        if self.is_air(now) || self.p.info(now).has_tag("minecraft:replaceable_by_mushrooms") {
            self.set_block(pos, s, flag::ALL);
        }
    }

    /// `HugeFungusFeature.place`.
    fn huge_fungus(&mut self, f: &Value, origin: Pos) -> Option<bool> {
        let base = self.json_state(f.get("valid_base_block")?)?;
        let stem = self.json_state(f.get("stem_state")?)?;
        let hat = self.json_state(f.get("hat_state")?)?;
        let decor = self.json_state(f.get("decor_state")?)?;
        let replaceable = json_pred(f.get("replaceable_blocks")?)?;
        let planted = f.get("planted").and_then(Value::as_bool).unwrap_or(false);
        if !self.is(self.get(origin.below()), self.block(base)) {
            return Some(false);
        }
        let mut height = self.random.next_int(10) + 4;
        if self.random.next_int(12) == 0 {
            height *= 2;
        }
        if !planted && origin.y + height + 1 > self.max_y() - self.min_y() {
            return Some(false);
        }
        let huge = !planted && self.random.next_float() < 0.06;
        self.set_block(origin, self.air(), flag::INVISIBLE | flag::SKIP_BLOCK_ENTITY_SIDEEFFECTS);
        let fungus = Fungus { hat, decor, replaceable };

        // `placeStem`.
        let r = huge as i32;
        for dx in -r..=r {
            for dz in -r..=r {
                let corner = huge && dx.abs() == r && dz.abs() == r;
                for dy in 0..height {
                    let pos = at(origin, dx, dy, dz);
                    if !self.fungus_replaceable(&fungus, pos, true) {
                        continue;
                    }
                    if planted {
                        if !self.is_air(self.get(pos.below())) {
                            self.destroy_block(pos, true, crate::level::UPDATE_LIMIT);
                        }
                        self.set_block(pos, stem, flag::ALL);
                    } else if !corner || self.random.next_float() < 0.1 {
                        self.set_block(pos, stem, flag::ALL);
                    }
                }
            }
        }

        // `placeHat`.
        let vines = self.p.info(hat).id == "minecraft:nether_wart_block";
        let hat_height = (self.random.next_int(1 + height / 3) + 5).min(height);
        let start = height - hat_height;
        for dy in start..=height {
            let mut r = if dy < height - self.random.next_int(3) { 2 } else { 1 };
            if hat_height > 8 && dy < start + 4 {
                r = 3;
            }
            if huge {
                r += 1;
            }
            for dx in -r..=r {
                for dz in -r..=r {
                    let x_edge = dx == -r || dx == r;
                    let z_edge = dz == -r || dz == r;
                    let inner = !x_edge && !z_edge && dy != height;
                    let corner = x_edge && z_edge;
                    let bottom = dy < start + 3;
                    let pos = at(origin, dx, dy, dz);
                    if !self.fungus_replaceable(&fungus, pos, false) {
                        continue;
                    }
                    if planted && !self.is_air(self.get(pos.below())) {
                        self.destroy_block(pos, true, crate::level::UPDATE_LIMIT);
                    }
                    if bottom {
                        if !inner {
                            self.hat_drop_block(&fungus, pos, vines);
                        }
                    } else if inner {
                        self.hat_block(&fungus, pos, 0.1, 0.2, if vines { 0.1 } else { 0.0 });
                    } else if corner {
                        self.hat_block(&fungus, pos, 0.01, 0.7, if vines { 0.083 } else { 0.0 });
                    } else {
                        self.hat_block(&fungus, pos, 5.0e-4, 0.98, if vines { 0.07 } else { 0.0 });
                    }
                }
            }
        }
        Some(true)
    }

    /// `HugeFungusFeature.isReplaceable`.
    fn fungus_replaceable(&self, f: &Fungus, pos: Pos, plants: bool) -> bool {
        self.p.has_flag(self.get(pos), flags::REPLACEABLE) || plants && self.pred(&f.replaceable, pos)
    }

    /// `HugeFungusFeature.placeHatBlock`.
    fn hat_block(&mut self, f: &Fungus, pos: Pos, decor: f32, hat: f32, vines: f32) {
        if self.random.next_float() < decor {
            self.set_block(pos, f.decor, flag::ALL);
        } else if self.random.next_float() < hat {
            self.set_block(pos, f.hat, flag::ALL);
            if self.random.next_float() < vines {
                self.weeping_vines(pos);
            }
        }
    }

    /// `HugeFungusFeature.placeHatDropBlock`.
    fn hat_drop_block(&mut self, f: &Fungus, pos: Pos, vines: bool) {
        if self.is(self.get(pos.below()), self.block(f.hat)) {
            self.set_block(pos, f.hat, flag::ALL);
        } else if (self.random.next_float() as f64) < 0.15 {
            self.set_block(pos, f.hat, flag::ALL);
            if vines && self.random.next_int(11) == 0 {
                self.weeping_vines(pos);
            }
        }
    }

    /// `HugeFungusFeature.tryPlaceWeepingVines` and `placeWeepingVinesColumn`.
    fn weeping_vines(&mut self, hat: Pos) {
        let mut pos = hat.below();
        if !self.is_air(self.get(pos)) {
            return;
        }
        let mut goal = self.random.next_int(5) + 1;
        if self.random.next_int(7) == 0 {
            goal *= 2;
        }
        let (Some(head), Some(body)) = (self.default_by_id("minecraft:weeping_vines"), self.default_by_id("minecraft:weeping_vines_plant"))
        else {
            return;
        };
        for h in 0..=goal {
            if self.is_air(self.get(pos)) {
                if h == goal || !self.is_air(self.get(pos.below())) {
                    let age = self.random.next_int(3) + 23;
                    self.set_block(pos, self.p.data.with(head, "age", &age.to_string()), flag::CLIENTS);
                    break;
                }
                self.set_block(pos, body, flag::CLIENTS);
            }
            pos = pos.below();
        }
    }
}

/// A `HugeFungusFeature`'s blocks.
struct Fungus {
    hat: StateId,
    decor: StateId,
    replaceable: Pred,
}

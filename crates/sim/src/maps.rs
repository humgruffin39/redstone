//! Maps (`MapItem`, `MapItemSavedData`, `MapBanner`, `MapFrame`, `EmptyMapItem`): the picture a
//! player holding one draws around itself, and the markers of players, item frames and banners.
//!
//! What the server sends its clients about them (`MapPatch`, the update packets) is not kept.

use crate::Sim;
use crate::attached::AttachedKind;
use crate::entity::EntityKind;
use crate::living::Slot;
use crate::loot::{component, nbt_int, set_component};
use crate::dimension::Dimension;
use crate::workstation::MAP_POST_PROCESSING;
use crate::world::Stack;
use rdk_core::nbt::Nbt;
use rdk_core::recipes::RecipeKind;
use rdk_core::{Dir, Pos};
use std::collections::{BTreeMap, HashMap};

/// `MapColor`'s colours, by id.
const MAP_COLORS: [u32; 62] = [
    0x000000, 0x7fb238, 0xf7e9a3, 0xc7c7c7, 0xff0000, 0xa0a0ff, 0xa7a7a7, 0x007c00,
    0xffffff, 0xa4a8b8, 0x976d4d, 0x707070, 0x4040ff, 0x8f7748, 0xfffcf5, 0xd87f33,
    0xb24cd8, 0x6699d8, 0xe5e533, 0x7fcc19, 0xf27fa5, 0x4c4c4c, 0x999999, 0x4c7f99,
    0x7f3fb2, 0x334cb2, 0x664c33, 0x667f33, 0x993333, 0x191919, 0xfaee4d, 0x5cdbd5,
    0x4a80ff, 0x00d93a, 0x815631, 0x700200, 0xd1b1a1, 0x9f5224, 0x95576c, 0x706c8a,
    0xba8524, 0x677535, 0xa04d4e, 0x392923, 0x876b62, 0x575c5c, 0x7a4958, 0x4c3e5c,
    0x4c3223, 0x4c522a, 0x8e3c2e, 0x251610, 0xbd3031, 0x943f61, 0x5c191d, 0x167e86,
    0x3a8e8c, 0x562c3e, 0x14b485, 0x646464, 0xd8af93, 0x7fa796,
];

const DIRT: u8 = 10;
const STONE: u8 = 11;
const WATER: u8 = 12;

/// `MapColor.Brightness`' ids.
const LOW: u8 = 0;
const NORMAL: u8 = 1;
const HIGH: u8 = 2;

/// `MapDecoration`, whose type is an id of `MapDecorationTypes`.
#[derive(Clone, Debug, PartialEq)]
pub struct MapDecoration {
    pub kind: String,
    pub x: i8,
    pub y: i8,
    pub rot: i8,
    pub name: Option<Nbt>,
}

/// `MapBanner`.
#[derive(Clone, Debug, PartialEq)]
struct MapBanner {
    pos: Pos,
    /// The dye colour's name.
    color: String,
    name: Option<Nbt>,
}

/// `MapFrame`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct MapFrame {
    entity: u64,
}

/// `MapItemSavedData.HoldingPlayer`.
#[derive(Clone, Copy, Debug)]
struct HoldingPlayer {
    uid: u64,
    step: i32,
}

/// `MapItemSavedData`.
#[derive(Clone, Debug)]
pub struct MapData {
    pub dimension: Dimension,
    pub center_x: i32,
    pub center_z: i32,
    pub scale: u8,
    pub tracking_position: bool,
    pub unlimited_tracking: bool,
    pub locked: bool,
    /// 128 rows of 128 `MapColor.getPackedId`s.
    pub colors: Vec<u8>,
    carried_by: Vec<HoldingPlayer>,
    banners: HashMap<Pos, MapBanner>,
    /// In the order put, as the game's linked map keeps them.
    decorations: Vec<(String, MapDecoration)>,
    frames: HashMap<Pos, MapFrame>,
    tracked: i32,
}

/// The maps of a server (`MapIndex` and its `MapItemSavedData`s).
#[derive(Clone, Default)]
pub(crate) struct Maps {
    data: BTreeMap<i32, MapData>,
    /// One past `MapIndex.lastMapId`.
    next: i32,
}

/// `Player.getPlainTextName`, which a player entity here has none of: a name of its own.
fn player_key(uid: u64) -> String {
    format!("Player{uid}")
}

fn frame_key(uid: u64) -> String {
    format!("frame-{uid}")
}

fn banner_key(pos: Pos) -> String {
    format!("banner-{},{},{}", pos.x, pos.y, pos.z)
}

/// `MapDecorationType.trackCount`.
fn track_count(kind: &str) -> bool {
    let k = kind.trim_start_matches("minecraft:");
    k.starts_with("banner_")
        || matches!(k, "player" | "frame" | "red_marker" | "blue_marker" | "player_off_map" | "player_off_limits")
}

/// `MapItemSavedData.clampMapCoordinate`.
fn clamp_map_coordinate(d: f32) -> i8 {
    if d <= -63.0 {
        -128
    } else if d >= 63.0 {
        127
    } else {
        // `(byte)(d * 2.0F + 0.5)`.
        ((d * 2.0) as f64 + 0.5) as i32 as i8
    }
}

/// `MapItemSavedData.isInsideMap`.
fn is_inside_map(x: f32, y: f32) -> bool {
    x >= -63.0 && y >= -63.0 && x <= 63.0 && y <= 63.0
}

/// `calculateRotation`, outside the Nether.
fn map_rotation(y_rot: f64) -> i8 {
    let adjusted = if y_rot < 0.0 { y_rot - 8.0 } else { y_rot + 8.0 };
    (adjusted * 16.0 / 360.0) as i32 as i8
}

impl MapData {
    /// `MapItemSavedData.createFresh`.
    fn fresh(dimension: Dimension, origin: [f64; 2], scale: u8, tracking_position: bool, unlimited_tracking: bool) -> MapData {
        let [origin_x, origin_z] = origin;
        let size = 128 * (1 << scale);
        let area = |o: f64| ((o + 64.0) / size as f64).floor() as i32;
        MapData {
            dimension,
            center_x: area(origin_x) * size + size / 2 - 64,
            center_z: area(origin_z) * size + size / 2 - 64,
            scale,
            tracking_position,
            unlimited_tracking,
            locked: false,
            colors: vec![0; 128 * 128],
            carried_by: Vec::new(),
            banners: HashMap::new(),
            decorations: Vec::new(),
            frames: HashMap::new(),
            tracked: 0,
        }
    }

    /// `locked`: a copy that no longer changes. The frames' records stay behind; their markers
    /// do not.
    fn locked(&self) -> MapData {
        MapData { locked: true, carried_by: Vec::new(), frames: HashMap::new(), ..self.clone() }
    }

    /// `scaled`: an empty map a scale larger.
    fn scaled(&self) -> MapData {
        let scale = (self.scale + 1).min(4);
        let center = [self.center_x as f64, self.center_z as f64];
        MapData::fresh(self.dimension, center, scale, self.tracking_position, self.unlimited_tracking)
    }

    /// `getDecorations`, with the key of each.
    pub fn decorations(&self) -> &[(String, MapDecoration)] {
        &self.decorations
    }

    /// `isTrackedCountOverLimit(256)`.
    pub(crate) fn tracked_over_limit(&self) -> bool {
        self.tracked > 256
    }

    fn remove_decoration(&mut self, key: &str) {
        if let Some(at) = self.decorations.iter().position(|d| d.0 == key) {
            let (_, d) = self.decorations.remove(at);
            if track_count(&d.kind) {
                self.tracked -= 1;
            }
        }
    }

    fn add_decoration(&mut self, kind: &str, key: &str, x: f64, z: f64, rot: i8, name: Option<Nbt>) {
        let scaling = (1 << self.scale) as f32;
        let dx = (x - self.center_x as f64) as f32 / scaling;
        let dy = (z - self.center_z as f64) as f32 / scaling;
        // `calculateDecorationLocationAndType`.
        let kind = if is_inside_map(dx, dy) {
            kind
        } else if kind == "minecraft:player" {
            // `decorationTypeForPlayerOutsideMap`.
            if dx.abs() < 320.0 && dy.abs() < 320.0 {
                "minecraft:player_off_map"
            } else if self.unlimited_tracking {
                "minecraft:player_off_limits"
            } else {
                return self.remove_decoration(key);
            }
        } else if self.unlimited_tracking {
            kind
        } else {
            return self.remove_decoration(key);
        };
        let new = MapDecoration {
            kind: kind.to_string(),
            x: clamp_map_coordinate(dx),
            y: clamp_map_coordinate(dy),
            rot,
            name,
        };
        if track_count(kind) {
            self.tracked += 1;
        }
        match self.decorations.iter_mut().find(|d| d.0 == key) {
            Some(old) => {
                if track_count(&old.1.kind) {
                    self.tracked -= 1;
                }
                old.1 = new;
            }
            None => self.decorations.push((key.to_string(), new)),
        }
    }

    /// `getHoldingPlayer`, by its place in `carriedBy`.
    fn holding_player(&mut self, uid: u64) -> usize {
        self.carried_by.iter().position(|h| h.uid == uid).unwrap_or_else(|| {
            self.carried_by.push(HoldingPlayer { uid, step: 0 });
            self.carried_by.len() - 1
        })
    }

    /// `removedFromFrame`.
    pub(crate) fn removed_from_frame(&mut self, pos: Pos, uid: u64) {
        self.remove_decoration(&frame_key(uid));
        self.frames.remove(&pos);
    }
}

impl Sim {
    /// `MapItemSavedData.calculateRotation`: on a map of the Nether a marker spins with the
    /// game time.
    fn map_rotation(&self, map: Dimension, y_rot: f64) -> i8 {
        if map != Dimension::TheNether {
            return map_rotation(y_rot);
        }
        let s = (self.game_time() / 10) as i32;
        let n = s.wrapping_mul(s).wrapping_mul(34187121).wrapping_add(s.wrapping_mul(121));
        (n >> 15 & 15) as i8
    }

    /// The id in a stack's `minecraft:map_id`.
    fn map_id(st: &Stack) -> Option<i32> {
        component(st, "minecraft:map_id").as_ref().and_then(nbt_int)
    }

    /// `MapItem.getSavedData(stack, level)`.
    pub fn map_data(&self, st: &Stack) -> Option<&MapData> {
        self.maps.data.get(&Self::map_id(st)?)
    }

    pub(crate) fn map_data_mut(&mut self, st: &Stack) -> Option<&mut MapData> {
        self.maps.data.get_mut(&Self::map_id(st)?)
    }

    /// `getFreeMapId` and `setMapData`.
    fn add_map_data(&mut self, data: MapData) -> i32 {
        let id = self.maps.next;
        self.maps.next += 1;
        self.maps.data.insert(id, data);
        id
    }

    /// `MapItem.create`: a filled map of the area around `x`, `z`.
    pub fn create_map(&mut self, x: i32, z: i32, scale: u8, track_position: bool, unlimited_tracking: bool) -> Stack {
        let data = MapData::fresh(self.dimension(), [x as f64, z as f64], scale, track_position, unlimited_tracking);
        let id = self.add_map_data(data);
        let mut st = self.stack_of("minecraft:filled_map");
        set_component(&mut st, "minecraft:map_id", Nbt::Int(id));
        st
    }

    /// `MapItem.scaleMap`: the stack becomes a map a scale larger.
    pub fn scale_map(&mut self, st: &mut Stack) {
        if let Some(new) = self.map_data(st).map(MapData::scaled) {
            let id = self.add_map_data(new);
            set_component(st, "minecraft:map_id", Nbt::Int(id));
        }
    }

    /// `MapItem.lockMap`: the stack becomes a copy that no longer changes.
    pub fn lock_map(&mut self, st: &mut Stack) {
        if let Some(new) = self.map_data(st).map(MapData::locked) {
            let id = self.add_map_data(new);
            set_component(st, "minecraft:map_id", Nbt::Int(id));
        }
    }

    /// `MapExtendingRecipe`: the map in a grid of paper, a scale larger once it is taken. `None`
    /// when the grid is none of it; the recipe data has its items.
    pub(crate) fn map_extending(&self, grid: &crate::items::Grid) -> Option<Option<Stack>> {
        let recipe = self.p.data.recipes.iter().find_map(|r| match &r.kind {
            RecipeKind::Special(ty, v) if ty == "crafting_special_mapextending" => Some((v, r.result.clone())),
            _ => None,
        });
        let (fields, result) = recipe?;
        let is = |k: usize, field: &str| {
            let cell = grid[k].as_ref()?;
            let wanted = fields.get(field)?;
            self.stack_is(&self.stack_of(&cell.item), wanted).then_some(cell)
        };
        for k in (0..9).filter(|&k| k != 4) {
            is(k, "material")?;
        }
        let map = is(4, "map")?;
        let mut st = self.stack_of(&map.item);
        st.components = map.components.clone();
        if self.map_data(&st).is_none_or(|d| d.scale >= 4) {
            return Some(None);
        }
        if let Some(item) = result {
            st = Stack { components: st.components, ..self.stack_of(&item) };
        }
        set_component(&mut st, MAP_POST_PROCESSING, Nbt::String("scale".into()));
        Some(Some(st))
    }

    /// Player `i`'s `Inventory.contains(mapMatcher(stack))`.
    fn carries_map(&self, i: usize, st: &Stack) -> bool {
        let id = Self::map_id(st);
        (0..43).any(|s| self.inv_get(i, s).is_some_and(|x| x.item == st.item && Self::map_id(&x) == id))
    }

    /// `hasMapInvisibilityItemEquipped`.
    fn hides_from_maps(&self, i: usize) -> bool {
        [Slot::Feet, Slot::Legs, Slot::Chest, Slot::Head, Slot::Body, Slot::Saddle].into_iter().any(|s| {
            self.living(i).item(s).filter(|x| x.count > 0).and_then(|x| self.p.data.item(&x.item)).is_some_and(|x| x.has_tag("minecraft:map_invisibility_equipment"))
        })
    }

    /// `MapItemSavedData.tickCarriedBy(player, stack, frame)`.
    fn map_tick_carried_by(&mut self, i: usize, st: &Stack, frame: Option<usize>) {
        let Some(id) = Self::map_id(st) else { return };
        let Some(mut data) = self.maps.data.remove(&id) else { return };
        let uid = self.entities[i].uid;
        data.holding_player(uid);
        if !self.carries_map(i, st) {
            data.remove_decoration(&player_key(uid));
        }
        let mut n = 0;
        while n < data.carried_by.len() {
            let other = data.carried_by[n].uid;
            // A player in another level is still there, but only marked on a map of its own.
            let found = self.with_found(|s| s.index_of(other), |s, j| {
                let at = s.entities[j].pos;
                let marked = frame.is_none() && s.dimension() == data.dimension && data.tracking_position;
                (frame.is_some() || s.carries_map(j, st), marked.then(|| (at, s.living(j).y_rot as f64)), s.hides_from_maps(j))
            });
            match found {
                Some((true, mark, _)) => {
                    if let Some((at, y_rot)) = mark {
                        let rot = self.map_rotation(data.dimension, y_rot);
                        data.add_decoration("minecraft:player", &player_key(other), at[0], at[2], rot, None);
                    }
                }
                _ => {
                    data.carried_by.remove(n);
                    data.remove_decoration(&player_key(other));
                }
            }
            if other != uid && found.is_some_and(|f| f.2) {
                data.remove_decoration(&player_key(other));
            }
            // The game steps on even after taking one out, and so passes over the next.
            n += 1;
        }
        if let Some(f) = frame.filter(|_| data.tracking_position) {
            let me = self.entities[f].uid;
            let (pos, facing) = (self.attached(f).pos, self.attached(f).facing);
            if let Some(old) = data.frames.get(&pos).copied()
                && old.entity != me
            {
                data.remove_decoration(&frame_key(old.entity));
            }
            // `Direction.get2DDataValue`, -1 for up and down.
            let turn = match facing {
                Dir::South => 0,
                Dir::West => 1,
                Dir::North => 2,
                Dir::East => 3,
                Dir::Up | Dir::Down => -1,
            };
            data.add_decoration("minecraft:frame", &frame_key(me), pos.x as f64, pos.z as f64, self.map_rotation(data.dimension, (turn * 90) as f64), None);
            data.frames.insert(pos, MapFrame { entity: me });
        }
        if let Some(Nbt::Compound(given)) = component(st, "minecraft:map_decorations") {
            // The game goes through a hash map; by key here.
            let mut given: Vec<_> = given.into_iter().filter(|(k, _)| data.decorations.iter().all(|d| d.0 != *k)).collect();
            given.sort_by(|a, b| a.0.cmp(&b.0));
            for (key, v) in given {
                let Nbt::Compound(m) = v else { continue };
                let num = |k: &str| match m.get(k) {
                    Some(Nbt::Double(v)) => *v,
                    Some(Nbt::Float(v)) => *v as f64,
                    Some(v) => nbt_int(v).unwrap_or(0) as f64,
                    None => 0.0,
                };
                let Some(Nbt::String(kind)) = m.get("type") else { continue };
                let kind = if kind.contains(':') { kind.clone() } else { format!("minecraft:{kind}") };
                data.add_decoration(&kind, &key, num("x"), num("z"), self.map_rotation(data.dimension, num("rotation") as f32 as f64), None);
            }
        }
        self.maps.data.insert(id, data);
    }

    /// `MapItem.inventoryTick` of the stack `st` player `i` carries, in `hand` or not.
    fn map_inventory_tick(&mut self, i: usize, st: &Stack, hand: bool) {
        if st.item != "minecraft:filled_map" || self.map_data(st).is_none() {
            return;
        }
        self.map_tick_carried_by(i, st, None);
        if hand && self.map_data(st).is_some_and(|d| !d.locked) {
            self.map_update(i, st);
        }
    }

    /// `Inventory.tick` of player `i`: `inventoryTick` of the 36 slots, which only a map has
    /// something to do in for a player.
    pub(crate) fn player_inventory_tick(&mut self, i: usize) {
        if self.maps.data.is_empty() {
            return;
        }
        let selected = self.player_state(i).map(|p| p.inventory.selected);
        for slot in 0..36 {
            if let Some(st) = self.inv_get(i, slot) {
                self.map_inventory_tick(i, &st, Some(slot) == selected);
            }
        }
    }

    /// `EntityEquipment.tick` of player `i`: `inventoryTick` of what it wears and holds in the
    /// off hand. The main hand's item is the inventory's.
    pub(crate) fn player_equipment_tick(&mut self, i: usize) {
        if self.maps.data.is_empty() {
            return;
        }
        // `EquipmentSlot`'s order.
        for slot in [Slot::OffHand, Slot::Feet, Slot::Legs, Slot::Chest, Slot::Head, Slot::Body, Slot::Saddle] {
            if let Some(st) = self.living(i).item(slot).filter(|s| s.count > 0).cloned() {
                self.map_inventory_tick(i, &st, slot == Slot::OffHand);
            }
        }
    }

    /// `ServerEntity.sendChanges` of each item frame, which every ten ticks marks the frame on
    /// the map it holds.
    pub(crate) fn track_framed_maps(&mut self) {
        for f in 0..self.entities.len() {
            if !self.entities[f].alive || !matches!(self.entities[f].kind, EntityKind::Attached(_)) {
                continue;
            }
            let AttachedKind::ItemFrame { item, .. } = &self.attached(f).kind else { continue };
            let item = item.clone().filter(|s| s.item == "minecraft:filled_map" && s.count > 0);
            let a = self.attached_mut(f);
            let due = a.tracked % 10 == 0;
            a.tracked += 1;
            let Some(st) = item.filter(|_| due) else { continue };
            for i in 0..self.entities.len() {
                if self.entities[i].alive && self.is_player(i) {
                    self.map_tick_carried_by(i, &st, Some(f));
                }
            }
        }
    }

    /// `MapBanner.fromWorld`.
    fn map_banner(&self, pos: Pos) -> Option<MapBanner> {
        let info = self.p.info(self.get(pos));
        if !info.is_a("AbstractBannerBlock") || self.bes.get(pos).is_none() {
            return None;
        }
        let id = info.id.trim_start_matches("minecraft:");
        let color = id.strip_suffix("_wall_banner").or_else(|| id.strip_suffix("_banner"))?.to_string();
        Some(MapBanner { pos, color, name: self.be_tag(pos, "CustomName") })
    }

    /// `MapItemSavedData.toggleBanner`: marks the banner at `pos` on the map, or takes its mark
    /// off again. `None` for a stack without map data.
    pub(crate) fn map_toggle_banner(&mut self, st: &Stack, pos: Pos) -> Option<bool> {
        let banner = self.map_banner(pos);
        let rot = self.map_rotation(self.map_data(st)?.dimension, 180.0);
        let data = self.map_data_mut(st)?;
        let (x, z) = (pos.x as f64 + 0.5, pos.z as f64 + 0.5);
        let scale = (1 << data.scale) as f64;
        let (dx, dy) = ((x - data.center_x as f64) / scale, (z - data.center_z as f64) / scale);
        if !(dx >= -63.0 && dy >= -63.0 && dx <= 63.0 && dy <= 63.0) {
            return Some(false);
        }
        let Some(banner) = banner else { return Some(false) };
        let key = banner_key(pos);
        if data.banners.get(&pos) == Some(&banner) {
            data.banners.remove(&pos);
            data.remove_decoration(&key);
            return Some(true);
        }
        if data.tracked_over_limit() {
            return Some(false);
        }
        data.add_decoration(&format!("minecraft:banner_{}", banner.color), &key, x, z, rot, banner.name.clone());
        data.banners.insert(pos, banner);
        Some(true)
    }

    /// `checkBanners`: a mark goes when its banner is no longer what it was.
    fn map_check_banners(&self, data: &mut MapData, x: i32, z: i32) {
        if data.banners.is_empty() {
            return;
        }
        let here: Vec<Pos> = data.banners.keys().filter(|p| p.x == x && p.z == z).copied().collect();
        for p in here {
            if data.banners.get(&p) != self.map_banner(p).as_ref() {
                data.banners.remove(&p);
                data.remove_decoration(&banner_key(p));
            }
        }
    }

    /// `BlockState.getMapColor`, by its id.
    fn map_color(&self, s: rdk_core::data::StateId) -> u8 {
        let color = self.p.data.state(s).color;
        MAP_COLORS.iter().position(|&c| c == color).unwrap_or(0) as u8
    }

    /// `MapItem.update`: player `i` draws a sixteenth of the columns around it.
    fn map_update(&mut self, i: usize, st: &Stack) {
        let Some(id) = Self::map_id(st) else { return };
        if self.maps.data.get(&id).is_none_or(|d| d.dimension != self.dimension()) {
            return;
        }
        let Some(mut data) = self.maps.data.remove(&id) else { return };
        let scale = 1 << data.scale;
        let (cx, cz) = (data.center_x, data.center_z);
        let at = self.entities[i].pos;
        let px = (at[0] - cx as f64).floor() as i32 / scale + 64;
        let py = (at[2] - cz as f64).floor() as i32 / scale + 64;
        let ceiling = self.rules.dimension.kind().has_ceiling;
        let radius = if ceiling { 128 / scale / 2 } else { 128 / scale };
        let h = data.holding_player(self.entities[i].uid);
        data.carried_by[h].step += 1;
        let step = data.carried_by[h].step;
        let mut changed = false;
        for x in px - radius + 1..px + radius {
            if x & 15 != step & 15 && !changed {
                continue;
            }
            changed = false;
            let mut previous = 0.0f64;
            for y in py - radius - 1..py + radius {
                if !(0..128).contains(&x) || !(-1..128).contains(&y) {
                    continue;
                }
                let dist = (x - px) * (x - px) + (y - py) * (y - py);
                let dither = dist > (radius - 2) * (radius - 2);
                let min_x = (cx / scale + x - 64) * scale;
                let min_z = (cz / scale + y - 64) * scale;
                // `LinkedHashMultiset`: counts in the order first added.
                let mut counts: Vec<(u8, i32)> = Vec::new();
                let mut depth = 0;
                let mut height = 0.0f64;
                if ceiling {
                    // Under a roof the map shows noise of dirt and stone.
                    let n = min_x.wrapping_add(min_z.wrapping_mul(231871));
                    let n = n.wrapping_mul(n).wrapping_mul(31287121).wrapping_add(n.wrapping_mul(11));
                    counts.push(if n >> 20 & 1 == 0 { (DIRT, 10) } else { (STONE, 100) });
                    height = 100.0;
                }
                for dx in 0..if ceiling { 0 } else { scale } {
                    for dz in 0..scale {
                        let (column, color, water) = self.map_column(min_x + dx, min_z + dz);
                        depth += water;
                        self.map_check_banners(&mut data, min_x + dx, min_z + dz);
                        height += column as f64 / (scale * scale) as f64;
                        match counts.iter_mut().find(|c| c.0 == color) {
                            Some(c) => c.1 += 1,
                            None => counts.push((color, 1)),
                        }
                    }
                }
                depth /= scale * scale;
                // `copyHighestCountFirst`: of equal counts, the first added.
                let mut color = (0, 0);
                for c in counts {
                    if c.1 > color.1 {
                        color = c;
                    }
                }
                let color = color.0;
                let odd = ((x + y) & 1) as f64;
                let (diff, high, low) = if color == WATER {
                    // Deeper water is darker.
                    (-(depth as f64 * 0.1 + odd * 0.2), -0.5, -0.9)
                } else {
                    ((height - previous) * 4.0 / (scale + 4) as f64 + (odd - 0.5) * 0.4, 0.6, -0.6)
                };
                let brightness = if diff > high {
                    HIGH
                } else if diff < low {
                    LOW
                } else {
                    NORMAL
                };
                previous = height;
                if y >= 0 && dist < radius * radius && (!dither || odd != 0.0) {
                    // `updateColor`.
                    let packed = color << 2 | brightness;
                    let c = &mut data.colors[(x + y * 128) as usize];
                    changed |= *c != packed;
                    *c = packed;
                }
            }
        }
        self.maps.data.insert(id, data);
    }

    /// The highest block of a column with a map colour: its height, colour, and how deep the
    /// fluid it holds is.
    fn map_column(&self, x: i32, z: i32) -> (i32, u8, i32) {
        let min_y = self.rules.dimension.kind().min_y;
        let mut y = self.heightmap_world_surface(x, z).max(min_y);
        if y <= min_y {
            let bedrock = self.p.data.block_index("minecraft:bedrock").map(|b| self.p.default_of(b));
            return (y, bedrock.map_or(0, |s| self.map_color(s)), 0);
        }
        let mut s;
        loop {
            y -= 1;
            s = self.get(Pos::new(x, y, z));
            if self.map_color(s) != 0 || y <= min_y {
                break;
            }
        }
        let mut depth = 0;
        if y > min_y && self.fluid(s).is_some() {
            let mut solid = y - 1;
            loop {
                let below = self.get(Pos::new(x, solid, z));
                solid -= 1;
                depth += 1;
                if solid <= min_y || self.fluid(below).is_none() {
                    break;
                }
            }
            // `getCorrectStateForFluidBlock`.
            if !self.sturdy(s, Dir::Up, rdk_core::data::Support::Full) {
                s = self.legacy_block(self.fluid(s));
            }
        }
        (y, self.map_color(s), depth)
    }

    /// `EmptyMapItem.use` by the player entity `player`: a new map around it, in its hand if that
    /// was the last empty one, else in the inventory or dropped.
    pub fn use_empty_map(&mut self, player: u64, hand: Slot) -> bool {
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i)) else { return false };
        self.acting_as(player, hand, |sim| {
            if sim.hand_get().is_none_or(|s| s.item != "minecraft:map") {
                return false;
            }
            sim.hand_consume(1);
            let p = sim.entities[i].block_pos();
            let map = sim.create_map(p.x, p.z, 0, true, false);
            if sim.hand_get().is_none() {
                sim.hand_set(Some(map));
            } else {
                sim.actor_give(map);
            }
            true
        })
    }
}

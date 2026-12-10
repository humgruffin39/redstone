//! Points of interest: `PoiTypes`, `PoiRecord`, `PoiSection` and `PoiManager`, kept as blocks
//! change (`ServerLevel.updatePOIOnBlockStateChange`), and the searches brains use to find job
//! sites, beds, bells, hives and the like.
//!
//! The manager keeps a section for each 16-cube that ever held a point. A section lists its
//! points by type and each type's points in a `HashSet<PoiRecord>`, hashed by position, which
//! [`PosSet`] walks in the game's order. The types of a section are a `HashMap` keyed by
//! `Holder<PoiType>`, whose order is by identity hash and cannot be known: the simulator walks
//! them in registry order, which searches over more than one type (any job site, the village
//! types) may not match; searches over one type do.
//!
//! The API, for brains (`Sim` methods): [`Sim::poi_type_at`], [`Sim::poi_exists`],
//! [`Sim::poi_in_range`], [`Sim::poi_find_all_closest_first_with_type`], [`Sim::poi_find_closest`],
//! [`Sim::poi_find`], [`Sim::poi_take`], [`Sim::poi_get_random`], [`Sim::poi_release`],
//! [`Sim::poi_count_in_range`], [`Sim::poi_sections_to_village`] and [`Sim::poi_is_village`].

use crate::Sim;
use crate::jhash::PosSet;
use rdk_core::Pos;
use rdk_core::data::StateId;
use std::collections::{BTreeMap, HashMap};

/// `PoiTypes`, in registry order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PoiType {
    Armorer,
    Butcher,
    Cartographer,
    Cleric,
    Farmer,
    Fisherman,
    Fletcher,
    Leatherworker,
    Librarian,
    Mason,
    Shepherd,
    Toolsmith,
    Weaponsmith,
    Home,
    Meeting,
    Beehive,
    BeeNest,
    NetherPortal,
    Lodestone,
    TestInstance,
    LightningRod,
}

impl PoiType {
    /// Every type, in registry order.
    pub const ALL: [PoiType; 21] = [
        PoiType::Armorer,
        PoiType::Butcher,
        PoiType::Cartographer,
        PoiType::Cleric,
        PoiType::Farmer,
        PoiType::Fisherman,
        PoiType::Fletcher,
        PoiType::Leatherworker,
        PoiType::Librarian,
        PoiType::Mason,
        PoiType::Shepherd,
        PoiType::Toolsmith,
        PoiType::Weaponsmith,
        PoiType::Home,
        PoiType::Meeting,
        PoiType::Beehive,
        PoiType::BeeNest,
        PoiType::NetherPortal,
        PoiType::Lodestone,
        PoiType::TestInstance,
        PoiType::LightningRod,
    ];

    /// The registry name.
    pub fn key(self) -> &'static str {
        match self {
            PoiType::Armorer => "minecraft:armorer",
            PoiType::Butcher => "minecraft:butcher",
            PoiType::Cartographer => "minecraft:cartographer",
            PoiType::Cleric => "minecraft:cleric",
            PoiType::Farmer => "minecraft:farmer",
            PoiType::Fisherman => "minecraft:fisherman",
            PoiType::Fletcher => "minecraft:fletcher",
            PoiType::Leatherworker => "minecraft:leatherworker",
            PoiType::Librarian => "minecraft:librarian",
            PoiType::Mason => "minecraft:mason",
            PoiType::Shepherd => "minecraft:shepherd",
            PoiType::Toolsmith => "minecraft:toolsmith",
            PoiType::Weaponsmith => "minecraft:weaponsmith",
            PoiType::Home => "minecraft:home",
            PoiType::Meeting => "minecraft:meeting",
            PoiType::Beehive => "minecraft:beehive",
            PoiType::BeeNest => "minecraft:bee_nest",
            PoiType::NetherPortal => "minecraft:nether_portal",
            PoiType::Lodestone => "minecraft:lodestone",
            PoiType::TestInstance => "minecraft:test_instance",
            PoiType::LightningRod => "minecraft:lightning_rod",
        }
    }

    /// `PoiType.maxTickets`: how many may claim it at once.
    pub fn max_tickets(self) -> i32 {
        if self.is_acquirable_job_site() || self == PoiType::Home {
            1
        } else if self == PoiType::Meeting {
            32
        } else {
            0
        }
    }

    /// `PoiType.validRange`: how near a claimant must be.
    pub fn valid_range(self) -> i32 {
        if self == PoiType::Meeting { 6 } else { 1 }
    }

    /// `PoiTypeTags.ACQUIRABLE_JOB_SITE`: the thirteen job sites.
    pub fn is_acquirable_job_site(self) -> bool {
        (self as usize) <= PoiType::Weaponsmith as usize
    }

    /// `PoiTypeTags.VILLAGE`: the job sites, homes and meeting points.
    pub fn is_village(self) -> bool {
        (self as usize) <= PoiType::Meeting as usize
    }

    /// `PoiTypeTags.BEE_HOME`.
    pub fn is_bee_home(self) -> bool {
        matches!(self, PoiType::Beehive | PoiType::BeeNest)
    }
}

/// `PoiManager.Occupancy`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Occupancy {
    HasSpace,
    IsOccupied,
    Any,
}

/// `PoiRecord`: a point, its type and how many more may claim it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoiRecord {
    pub pos: Pos,
    pub kind: PoiType,
    pub free_tickets: i32,
}

impl PoiRecord {
    /// `hasSpace`.
    pub fn has_space(&self) -> bool {
        self.free_tickets > 0
    }

    /// `isOccupied`.
    pub fn is_occupied(&self) -> bool {
        self.free_tickets != self.kind.max_tickets()
    }

    fn passes(&self, o: Occupancy) -> bool {
        match o {
            Occupancy::HasSpace => self.has_space(),
            Occupancy::IsOccupied => self.is_occupied(),
            Occupancy::Any => true,
        }
    }
}

/// `PoiSection`: the records by position, and by type (in registry order; see the module
/// documentation) as `HashSet`s.
#[derive(Clone, Debug, Default)]
struct PoiSection {
    records: HashMap<Pos, PoiRecord>,
    by_type: BTreeMap<PoiType, PosSet>,
}

impl PoiSection {
    /// `add(record)`: false if the same type is already there; another type there is replaced
    /// in `records` but stays in its own type's set, as in the game.
    fn add(&mut self, pos: Pos, kind: PoiType) -> bool {
        if let Some(old) = self.records.get(&pos)
            && old.kind == kind
        {
            return false;
        }
        self.records.insert(pos, PoiRecord { pos, kind, free_tickets: kind.max_tickets() });
        self.by_type.entry(kind).or_default().add(pos);
        true
    }

    /// `remove`: the type's set keeps its (emptied) table, as a `HashSet` does.
    fn remove(&mut self, pos: Pos) -> bool {
        let Some(r) = self.records.remove(&pos) else { return false };
        if let Some(set) = self.by_type.get_mut(&r.kind) {
            set.remove(pos);
        }
        true
    }

    /// `getRecords(predicate, occupancy)`.
    fn records(&self, pred: &dyn Fn(PoiType) -> bool, o: Occupancy, out: &mut Vec<PoiRecord>) {
        for (kind, set) in &self.by_type {
            if !pred(*kind) {
                continue;
            }
            for p in set.iter() {
                // A record replaced by another type stays in its old set but is the new one.
                let Some(r) = self.records.get(&p) else { continue };
                if r.passes(o) {
                    out.push(r.clone());
                }
            }
        }
    }
}

/// `PoiManager`: the sections by chunk, then by section height.
#[derive(Clone, Debug, Default)]
pub struct PoiManager {
    chunks: BTreeMap<(i32, i32), BTreeMap<i32, PoiSection>>,
}

/// Which generator a shuffle draws from.
#[derive(Clone, Copy, Debug)]
pub enum PoiRandom {
    /// `level.getRandom()`.
    Level,
    /// The entity's own `getRandom()`.
    Entity(usize),
}

fn section_of(p: Pos) -> (i32, i32, i32) {
    (p.x >> 4, p.y >> 4, p.z >> 4)
}

fn dist_sqr(a: Pos, b: Pos) -> f64 {
    let (dx, dy, dz) = ((a.x - b.x) as f64, (a.y - b.y) as f64, (a.z - b.z) as f64);
    dx * dx + dy * dy + dz * dz
}

impl PoiManager {
    fn section(&self, p: Pos) -> Option<&PoiSection> {
        let (x, y, z) = section_of(p);
        self.chunks.get(&(x, z))?.get(&y)
    }

    fn section_mut(&mut self, p: Pos) -> Option<&mut PoiSection> {
        let (x, y, z) = section_of(p);
        self.chunks.get_mut(&(x, z))?.get_mut(&y)
    }

    /// `add`: whether a record was added.
    pub fn add(&mut self, pos: Pos, kind: PoiType) -> bool {
        let (x, y, z) = section_of(pos);
        self.chunks.entry((x, z)).or_default().entry(y).or_default().add(pos, kind)
    }

    /// `remove`.
    pub fn remove(&mut self, pos: Pos) {
        if let Some(s) = self.section_mut(pos) {
            s.remove(pos);
        }
    }

    /// The record at `pos`.
    pub fn record(&self, pos: Pos) -> Option<&PoiRecord> {
        self.section(pos)?.records.get(&pos)
    }

    /// `getInChunk`: the chunk's sections from the bottom up.
    fn in_chunk(&self, cx: i32, cz: i32, pred: &dyn Fn(PoiType) -> bool, o: Occupancy, out: &mut Vec<PoiRecord>) {
        if let Some(secs) = self.chunks.get(&(cx, cz)) {
            for s in secs.values() {
                s.records(pred, o, out);
            }
        }
    }

    /// `getInSquare`: the chunks `ChunkPos.rangeClosed` walks (x fastest, then z), then the
    /// records within `radius` across.
    pub fn in_square(&self, pred: &dyn Fn(PoiType) -> bool, center: Pos, radius: i32, o: Occupancy) -> Vec<PoiRecord> {
        let chunk_radius = radius.div_euclid(16) + 1;
        let (ccx, ccz) = (center.x >> 4, center.z >> 4);
        let mut out = Vec::new();
        for cz in ccz - chunk_radius..=ccz + chunk_radius {
            for cx in ccx - chunk_radius..=ccx + chunk_radius {
                self.in_chunk(cx, cz, pred, o, &mut out);
            }
        }
        out.retain(|r| (r.pos.x - center.x).abs() <= radius && (r.pos.z - center.z).abs() <= radius);
        out
    }

    /// `getInRange`: within `radius` (`distSqr <= radius * radius`).
    pub fn in_range(&self, pred: &dyn Fn(PoiType) -> bool, center: Pos, radius: i32, o: Occupancy) -> Vec<PoiRecord> {
        let r2 = (radius * radius) as f64;
        let mut out = self.in_square(pred, center, radius, o);
        out.retain(|r| dist_sqr(r.pos, center) <= r2);
        out
    }

    /// `release`: `None` if no point was ever there (the game throws).
    pub fn release(&mut self, pos: Pos) -> Option<bool> {
        let r = self.section_mut(pos)?.records.get_mut(&pos)?;
        if r.free_tickets >= r.kind.max_tickets() {
            Some(false)
        } else {
            r.free_tickets += 1;
            Some(true)
        }
    }

    /// `acquireTicket` of the record at `pos`.
    fn acquire(&mut self, pos: Pos) -> bool {
        let Some(r) = self.section_mut(pos).and_then(|s| s.records.get_mut(&pos)) else { return false };
        if r.free_tickets <= 0 {
            false
        } else {
            r.free_tickets -= 1;
            true
        }
    }

    /// `isVillageCenter`: a section with a village point someone holds.
    fn is_village_center(&self, s: &PoiSection) -> bool {
        let mut out = Vec::new();
        s.records(&|t| t.is_village(), Occupancy::IsOccupied, &mut out);
        !out.is_empty()
    }

    /// `sectionsToVillage`: the `DistanceTracker`'s level, which spreads one per section to
    /// every neighbour (diagonals too) from the village centers, up to 7.
    pub fn sections_to_village(&self, section: (i32, i32, i32)) -> i32 {
        let mut best = 7;
        for (&(cx, cz), secs) in &self.chunks {
            for (&sy, s) in secs {
                let d = (cx - section.0).abs().max((sy - section.1).abs()).max((cz - section.2).abs());
                if d < best && self.is_village_center(s) {
                    best = d;
                }
            }
        }
        best
    }
}

impl Sim {
    /// `PoiTypes.forState`.
    pub fn poi_type_for_state(&self, s: StateId) -> Option<PoiType> {
        let id = self.p.info(s).id.as_str();
        let name = id.strip_prefix("minecraft:")?;
        Some(match name {
            "blast_furnace" => PoiType::Armorer,
            "smoker" => PoiType::Butcher,
            "cartography_table" => PoiType::Cartographer,
            "brewing_stand" => PoiType::Cleric,
            "composter" => PoiType::Farmer,
            "barrel" => PoiType::Fisherman,
            "fletching_table" => PoiType::Fletcher,
            "cauldron" | "lava_cauldron" | "water_cauldron" | "powder_snow_cauldron" => PoiType::Leatherworker,
            "lectern" => PoiType::Librarian,
            "stonecutter" => PoiType::Mason,
            "loom" => PoiType::Shepherd,
            "smithing_table" => PoiType::Toolsmith,
            "grindstone" => PoiType::Weaponsmith,
            "bell" => PoiType::Meeting,
            "beehive" => PoiType::Beehive,
            "bee_nest" => PoiType::BeeNest,
            "nether_portal" => PoiType::NetherPortal,
            "lodestone" => PoiType::Lodestone,
            "test_instance_block" => PoiType::TestInstance,
            // `Blocks.LIGHTNING_ROD`: the copper rods in every stage, waxed or not.
            n if n.ends_with("lightning_rod") => PoiType::LightningRod,
            // `Blocks.BED`: the sixteen colours, head half only.
            n if n.ends_with("_bed") && self.p.info(s).has_tag("minecraft:beds") => {
                if self.p.data.get(s, "part") == Some("head") {
                    PoiType::Home
                } else {
                    return None;
                }
            }
            _ => return None,
        })
    }

    /// `ServerLevel.updatePOIOnBlockStateChange`: when the point type a block makes changes,
    /// the old point goes and the new one comes (the server runs both at once, on its own
    /// thread).
    pub(crate) fn update_poi_on_block_state_change(&mut self, pos: Pos, old: StateId, new: StateId) {
        let (a, b) = (self.poi_type_for_state(old), self.poi_type_for_state(new));
        if a == b {
            return;
        }
        if a.is_some() {
            self.poi.remove(pos);
        }
        if let Some(t) = b {
            self.poi.add(pos, t);
        }
    }

    /// The point manager, to read.
    pub fn pois(&self) -> &PoiManager {
        &self.poi
    }

    /// `PoiManager.getType`.
    pub fn poi_type_at(&self, pos: Pos) -> Option<PoiType> {
        self.poi.record(pos).map(|r| r.kind)
    }

    /// `PoiManager.exists(pos, predicate)`.
    pub fn poi_exists(&self, pos: Pos, pred: impl Fn(PoiType) -> bool) -> bool {
        self.poi_type_at(pos).is_some_and(pred)
    }

    /// `PoiManager.getFreeTickets`.
    pub fn poi_free_tickets(&self, pos: Pos) -> i32 {
        self.poi.record(pos).map_or(0, |r| r.free_tickets)
    }

    /// `PoiManager.getInRange`.
    pub fn poi_in_range(&self, pred: impl Fn(PoiType) -> bool, center: Pos, radius: i32, o: Occupancy) -> Vec<PoiRecord> {
        self.poi.in_range(&pred, center, radius, o)
    }

    /// `PoiManager.getCountInRange`.
    pub fn poi_count_in_range(&self, pred: impl Fn(PoiType) -> bool, center: Pos, radius: i32, o: Occupancy) -> usize {
        self.poi.in_range(&pred, center, radius, o).len()
    }

    /// `PoiManager.findAllClosestFirstWithType`: by distance, stable.
    pub fn poi_find_all_closest_first_with_type(
        &mut self,
        pred: impl Fn(PoiType) -> bool,
        mut filter: impl FnMut(&mut Sim, Pos) -> bool,
        center: Pos,
        radius: i32,
        o: Occupancy,
    ) -> Vec<(PoiType, Pos)> {
        let mut out: Vec<(PoiType, Pos)> = Vec::new();
        for r in self.poi.in_range(&pred, center, radius, o) {
            if filter(self, r.pos) {
                out.push((r.kind, r.pos));
            }
        }
        out.sort_by(|a, b| dist_sqr(a.1, center).total_cmp(&dist_sqr(b.1, center)));
        out
    }

    /// `PoiManager.find`: the first in the search's order that passes the filter.
    pub fn poi_find(
        &mut self,
        pred: impl Fn(PoiType) -> bool,
        mut filter: impl FnMut(&mut Sim, Pos) -> bool,
        center: Pos,
        radius: i32,
        o: Occupancy,
    ) -> Option<Pos> {
        self.poi.in_range(&pred, center, radius, o).into_iter().map(|r| r.pos).find(|&p| filter(self, p))
    }

    /// `PoiManager.findClosest(predicate, filter, ...)`: the first of the nearest.
    pub fn poi_find_closest(
        &mut self,
        pred: impl Fn(PoiType) -> bool,
        mut filter: impl FnMut(&mut Sim, Pos) -> bool,
        center: Pos,
        radius: i32,
        o: Occupancy,
    ) -> Option<Pos> {
        let mut best: Option<Pos> = None;
        for r in self.poi.in_range(&pred, center, radius, o) {
            if !filter(self, r.pos) {
                continue;
            }
            // `Stream.min` keeps the first of equals.
            if best.is_none_or(|b| dist_sqr(r.pos, center) < dist_sqr(b, center)) {
                best = Some(r.pos);
            }
        }
        best
    }

    /// `PoiManager.findClosestWithType`.
    pub fn poi_find_closest_with_type(
        &self,
        pred: impl Fn(PoiType) -> bool,
        center: Pos,
        radius: i32,
        o: Occupancy,
    ) -> Option<(PoiType, Pos)> {
        let mut best: Option<(PoiType, Pos)> = None;
        for r in self.poi.in_range(&pred, center, radius, o) {
            if best.is_none_or(|b| dist_sqr(r.pos, center) < dist_sqr(b.1, center)) {
                best = Some((r.kind, r.pos));
            }
        }
        best
    }

    /// `PoiManager.take`: the first point with space that passes the filter, claimed.
    pub fn poi_take(
        &mut self,
        pred: impl Fn(PoiType) -> bool,
        mut filter: impl FnMut(&mut Sim, PoiType, Pos) -> bool,
        center: Pos,
        radius: i32,
    ) -> Option<Pos> {
        for r in self.poi.in_range(&pred, center, radius, Occupancy::HasSpace) {
            if filter(self, r.kind, r.pos) {
                self.poi.acquire(r.pos);
                return Some(r.pos);
            }
        }
        None
    }

    /// `PoiManager.getRandom`: the points shuffled (`Util.toShuffledList`), then the first that
    /// passes the filter.
    pub fn poi_get_random(
        &mut self,
        pred: impl Fn(PoiType) -> bool,
        mut filter: impl FnMut(&mut Sim, Pos) -> bool,
        o: Occupancy,
        center: Pos,
        radius: i32,
        random: PoiRandom,
    ) -> Option<Pos> {
        let mut list: Vec<Pos> = self.poi.in_range(&pred, center, radius, o).into_iter().map(|r| r.pos).collect();
        // `Util.shuffle`: for i from the size down to 2, swap i - 1 with `random.nextInt(i)`.
        for i in (2..=list.len()).rev() {
            // RANDOM: `random.nextInt(i)` in `Util.shuffle`, on the generator given.
            let j = match random {
                PoiRandom::Level => self.random.next_int(i as i32),
                PoiRandom::Entity(e) => self.entities[e].random.next_int(i as i32),
            } as usize;
            list.swap(i - 1, j);
        }
        list.into_iter().find(|&p| filter(self, p))
    }

    /// `PoiManager.release`: `None` if no point was ever registered there (the game throws).
    pub fn poi_release(&mut self, pos: Pos) -> Option<bool> {
        let r = self.poi.release(pos);
        if r.is_none() {
            self.note(pos, "a mob released a point of interest that was never registered, which crashes the game");
        }
        r
    }

    /// `PoiManager.sectionsToVillage(SectionPos.of(pos))`.
    pub fn poi_sections_to_village(&self, pos: Pos) -> i32 {
        self.poi.sections_to_village(section_of(pos))
    }

    /// `ServerLevel.isVillage(pos)`: `sectionsToVillage <= 1`.
    pub fn poi_is_village(&self, pos: Pos) -> bool {
        self.poi_sections_to_village(pos) <= 1
    }

    /// `ServerLevel.sectionsToVillage(SectionPos)` of a section.
    pub fn poi_section_distance_to_village(&self, section: (i32, i32, i32)) -> i32 {
        self.poi.sections_to_village(section)
    }
}

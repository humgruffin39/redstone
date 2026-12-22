//! Block light and sky light, as the game's light engine holds them once every pending light
//! update has run. A port of `LightEngine`, `BlockLightEngine`, `SkyLightEngine`,
//! `LayerLightSectionStorage`, `SkyLightSectionStorage` and `ChunkSkyLightSources`, and of the
//! readers in `LevelLightEngine` and `BlockAndLightGetter`.
//!
//! # How it runs
//!
//! Every block the world stores is logged as it changes. On the first question about light the
//! whole world so far is lit as if each block had just been placed into an empty world; after that,
//! each question first runs the changes logged since the last one, the way the game does at the
//! end of a tick: each section that stops or starts holding only air changes the sections whose
//! light is stored (`updateSectionStatus`), each block whose light properties changed
//! (`LightEngine.hasDifferentLightProperties`) is checked (`checkBlock`), and the engines then
//! spread decreases and increases from those blocks. The work is local to what changed; nothing is
//! recomputed for the whole world.
//!
//! # Timing
//!
//! The game runs light updates a little after the blocks change: they are queued and run by the
//! light engine at the end of the tick. The simulator answers as if they had already run. Daylight
//! detectors read the sky light, so a detector reading light that changed earlier in the same tick
//! may differ.
//!
//! The game runs each tick's changes as one batch; the simulator runs everything logged since the
//! last question as one batch. For blocks that end up surrounded by stored sections the result is
//! the same: the engine settles on the brightest path from each source. Only the engine's handling
//! of sections it does not store (sky light copied down from the section above, and sky light
//! spreading sideways out of such a column) can remember the order things happened in, in the game
//! as here.
//!
//! # Sky light
//!
//! Each column's sky sources are every position at or above its lowest source, the top of the
//! highest edge between two blocks that light cannot pass straight down
//! (`ChunkSkyLightSources.isEdgeOccluded`: the lower block dampens light, or the two faces
//! together close the edge). Sources hold 15 and spread down and sideways like any other light.
//! The engine reads `propagatesSkylightDown` only through the dampening it gives a block, so
//! [`StateInfo::skylight`](rdk_core::data::StateInfo::skylight) is not read here.
//!
//! # The world around the machine
//!
//! Every block the simulator does not store is air, and every chunk counts as loaded. So above the
//! highest block of each column the sky is open, with sky light 15, and the open air around a
//! machine is lit from the sky at 15 too. The real world around and above a build may differ: a
//! roof, a tree or the terrain over it changes its sky light, and the ground under it changes what
//! light can reach from below the simulated floor.

use crate::Sim;
use crate::world::{Blocks, FxMap};
use rdk_core::data::{GameData, StateId, flags};
use rdk_core::{Dir, Pos};
use std::collections::{HashSet, VecDeque};
use std::hash::BuildHasherDefault;
use std::sync::Arc;

type FxSet<K> = HashSet<K, BuildHasherDefault<crate::world::Fx>>;

/// A section position: block coordinates divided by 16.
type Sec = (i32, i32, i32);

/// One section's light levels, as a `DataLayer`, by `((y & 15) << 8) | ((z & 15) << 4) | (x & 15)`.
/// Copies of the world share it until one of them writes.
type Layer = Arc<[u8; 4096]>;

/// The run of changes past which a tick lights the world anyway, so the log stays small.
const LOG_LIMIT: usize = 1 << 16;

fn sec(p: Pos) -> Sec {
    (p.x >> 4, p.y >> 4, p.z >> 4)
}

fn index(x: i32, y: i32, z: i32) -> usize {
    (((y & 15) << 8) | ((z & 15) << 4) | (x & 15)) as usize
}

fn idx(p: Pos) -> usize {
    index(p.x, p.y, p.z)
}

/// `SectionPos.sectionToBlockCoord`, wrapping as Java's int shift does.
fn block_of(section: i32) -> i32 {
    section.wrapping_shl(4)
}

/// What the light engine reads of one block state.
#[derive(Clone, Copy)]
struct Prop {
    dampening: u8,
    emission: u8,
    air: bool,
    /// The occlusion shape's face masks, or `None` for `LightEngine.isEmptyShape`.
    faces: Option<[u16; 6]>,
}

/// The light properties of every state of one game.
struct Props {
    states: Vec<Prop>,
    faces: Vec<[u16; 16]>,
    air: StateId,
}

impl Props {
    fn new(data: &GameData, air: StateId) -> Props {
        let states = data
            .states
            .iter()
            .map(|s| Prop { dampening: s.dampening, emission: s.light, air: s.has(flags::AIR), faces: s.occlusion })
            .collect();
        Props { states, faces: data.faces.clone(), air }
    }

    fn get(&self, s: StateId) -> &Prop {
        &self.states[s as usize]
    }

    /// `LightEngine.getOpacity`.
    fn opacity(&self, s: StateId) -> i32 {
        (self.get(s).dampening as i32).max(1)
    }

    fn emission(&self, s: StateId) -> i32 {
        self.get(s).emission as i32
    }

    /// `LightEngine.isEmptyShape`.
    fn empty_shape(&self, s: StateId) -> bool {
        self.get(s).faces.is_none()
    }

    /// `LightEngine.getOcclusionShape(state, direction)`; `None` is `Shapes.empty()`.
    fn face(&self, s: StateId, d: Dir) -> Option<&[u16; 16]> {
        self.get(s).faces.map(|f| &self.faces[f[d as usize] as usize])
    }

    /// `Shapes.faceShapeOccludes`: whether the two faces together cover the whole side.
    fn face_occludes(a: Option<&[u16; 16]>, b: Option<&[u16; 16]>) -> bool {
        if a.is_none() && b.is_none() {
            return false;
        }
        (0..16).all(|r| a.map_or(0, |m| m[r]) | b.map_or(0, |m| m[r]) == 0xffff)
    }

    /// `LightEngine.shapeOccludes`.
    fn shape_occludes(&self, from: StateId, to: StateId, d: Dir) -> bool {
        Self::face_occludes(self.face(from, d), self.face(to, d.opposite()))
    }

    /// `ChunkSkyLightSources.isEdgeOccluded`.
    fn edge_occluded(&self, top: StateId, bottom: StateId) -> bool {
        self.get(bottom).dampening != 0 || Self::face_occludes(self.face(top, Dir::Down), self.face(bottom, Dir::Up))
    }

    /// `LightEngine.hasDifferentLightProperties`. The data only says whether the state uses its
    /// shape for light when it can also occlude, which is when the shape matters.
    fn different(&self, old: StateId, new: StateId) -> bool {
        let (o, n) = (self.get(old), self.get(new));
        new != old && (n.dampening != o.dampening || n.emission != o.emission || n.faces.is_some() || o.faces.is_some())
    }
}

/// `LightEngine.QueueEntry`: what a queued node carries.
mod entry {
    use rdk_core::Dir;

    const LEVEL_MASK: u64 = 15;
    const DIRECTIONS_MASK: u64 = 1008;
    const FROM_EMPTY_SHAPE: u64 = 1024;
    const INCREASE_FROM_EMISSION: u64 = 2048;

    fn bit(d: Dir) -> u64 {
        1 << (d as u64 + 4)
    }

    fn with_level(e: u64, level: i32) -> u64 {
        (e & !LEVEL_MASK) | (level as u64 & LEVEL_MASK)
    }

    fn empty(from_empty_shape: bool) -> u64 {
        if from_empty_shape { FROM_EMPTY_SHAPE } else { 0 }
    }

    pub fn decrease_skip_one_direction(old_level: i32, skip: Dir) -> u64 {
        with_level(DIRECTIONS_MASK & !bit(skip), old_level)
    }

    pub fn decrease_all_directions(old_level: i32) -> u64 {
        with_level(DIRECTIONS_MASK, old_level)
    }

    pub fn increase_light_from_emission(level: i32, from_empty_shape: bool) -> u64 {
        with_level(DIRECTIONS_MASK | INCREASE_FROM_EMISSION | empty(from_empty_shape), level)
    }

    pub fn increase_skip_one_direction(level: i32, from_empty_shape: bool, skip: Dir) -> u64 {
        with_level((DIRECTIONS_MASK & !bit(skip)) | empty(from_empty_shape), level)
    }

    pub fn increase_only_one_direction(level: i32, from_empty_shape: bool, d: Dir) -> u64 {
        with_level(bit(d) | empty(from_empty_shape), level)
    }

    pub fn level(e: u64) -> i32 {
        (e & LEVEL_MASK) as i32
    }

    pub fn is_from_empty_shape(e: u64) -> bool {
        e & FROM_EMPTY_SHAPE != 0
    }

    pub fn is_increase_from_emission(e: u64) -> bool {
        e & INCREASE_FROM_EMISSION != 0
    }

    pub fn should_propagate(e: u64, d: Dir) -> bool {
        e & bit(d) != 0
    }

    /// `LightEngine.PULL_LIGHT_IN_ENTRY`.
    pub fn pull_light_in() -> u64 {
        decrease_all_directions(1)
    }
}

/// Which sections hold light and their levels: `LayerLightSectionStorage`, with the sky's
/// `SkyLightSectionStorage` when `sky` is set. Light is on in every column.
#[derive(Clone)]
struct Storage {
    sky: bool,
    layers: FxMap<Sec, Layer>,
    /// `sectionStates`: bit 5 when the section holds blocks, bits 0-4 how many of its 26
    /// neighbours do.
    states: FxMap<Sec, u8>,
    to_remove: FxSet<Sec>,
    /// `topSections`: one above the highest stored section of each column of sections.
    top: FxMap<(i32, i32), i32>,
    /// `currentLowestY`: the lowest section ever stored, which is also `top`'s default.
    lowest: i32,
    /// `sectionsAffectedByLightUpdates`, by chunk, once somebody asks for them.
    affected: Option<FxSet<(i32, i32)>>,
}

const HAS_DATA: u8 = 32;
const NEIGHBORS: u8 = 31;

impl Storage {
    fn new(sky: bool) -> Storage {
        Storage {
            sky,
            layers: FxMap::default(),
            states: FxMap::default(),
            to_remove: FxSet::default(),
            top: FxMap::default(),
            lowest: i32::MAX,
            affected: None,
        }
    }

    /// `storingLightForSection`.
    fn storing(&self, s: Sec) -> bool {
        self.layers.contains_key(&s)
    }

    /// `getStoredLevel`.
    fn get(&self, p: Pos) -> i32 {
        self.layers.get(&sec(p)).map_or(0, |l| l[idx(p)] as i32)
    }

    /// `setStoredLevel`.
    fn set(&mut self, p: Pos, level: i32) {
        if let Some(l) = self.layers.get_mut(&sec(p)) {
            Arc::make_mut(l)[idx(p)] = level as u8;
            if let Some(affected) = &mut self.affected {
                for x in (p.x - 1) >> 4..=(p.x + 1) >> 4 {
                    affected.extend(((p.z - 1) >> 4..=(p.z + 1) >> 4).map(|z| (x, z)));
                }
            }
        }
    }

    fn top_of(&self, x: i32, z: i32) -> i32 {
        self.top.get(&(x, z)).copied().unwrap_or(self.lowest)
    }

    /// `hasLightDataAtOrBelow`.
    fn has_data_at_or_below(&self, sy: i32) -> bool {
        sy >= self.lowest
    }

    /// `isAboveData`.
    fn is_above_data(&self, s: Sec) -> bool {
        let top = self.top_of(s.0, s.2);
        top == self.lowest || s.1 >= top
    }

    /// `updateSectionStatus`.
    fn update_section_status(&mut self, s: Sec, empty: bool) {
        let state = self.states.get(&s).copied().unwrap_or(0);
        let new = if empty { state & !HAS_DATA } else { state | HAS_DATA };
        if state == new {
            return;
        }
        self.put_state(s, new);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if dx != 0 || dy != 0 || dz != 0 {
                        let n = (s.0 + dx, s.1 + dy, s.2 + dz);
                        let ns = self.states.get(&n).copied().unwrap_or(0);
                        let count = (ns & NEIGHBORS) as i32 + if empty { -1 } else { 1 };
                        assert!((0..=26).contains(&count), "neighbor count was not within range [0; 26]");
                        self.put_state(n, (ns & !NEIGHBORS) | count as u8);
                    }
                }
            }
        }
    }

    /// `putSectionState`.
    fn put_state(&mut self, s: Sec, state: u8) {
        if state != 0 {
            if self.states.insert(s, state).unwrap_or(0) == 0 {
                self.initialize(s);
            }
        } else if self.states.remove(&s).unwrap_or(0) != 0 {
            self.to_remove.insert(s);
        }
    }

    /// `initializeSection`.
    fn initialize(&mut self, s: Sec) {
        if !self.to_remove.remove(&s) {
            let layer = self.create_layer(s);
            self.layers.insert(s, layer);
            if self.sky {
                self.on_added(s);
            }
            if let Some(affected) = &mut self.affected {
                affected.extend((s.0 - 1..=s.0 + 1).flat_map(|x| (s.2 - 1..=s.2 + 1).map(move |z| (x, z))));
            }
        }
    }

    /// `createDataLayer`.
    fn create_layer(&self, s: Sec) -> Layer {
        if !self.sky {
            return Arc::new([0; 4096]);
        }
        let top = self.top_of(s.0, s.2);
        if top != self.lowest && s.1 < top {
            let mut above = (s.0, s.1 + 1, s.2);
            let data = loop {
                if let Some(l) = self.layers.get(&above) {
                    break l;
                }
                above.1 += 1;
            };
            // `repeatFirstLayer`: the bottom layer of the section above, all the way up.
            let mut out = [0; 4096];
            for chunk in out.as_chunks_mut::<256>().0 {
                chunk.copy_from_slice(&data[..256]);
            }
            Arc::new(out)
        } else {
            Arc::new([15; 4096])
        }
    }

    /// `SkyLightSectionStorage.onNodeAdded`.
    fn on_added(&mut self, s: Sec) {
        let y = s.1;
        if self.lowest > y {
            self.lowest = y;
        }
        if self.top_of(s.0, s.2) < y + 1 {
            self.top.insert((s.0, s.2), y + 1);
        }
    }

    /// `SkyLightSectionStorage.onNodeRemoved`.
    fn on_removed(&mut self, s: Sec) {
        let mut y = s.1;
        if self.top_of(s.0, s.2) == y + 1 {
            let mut new_top = s;
            while !self.storing(new_top) && self.has_data_at_or_below(y) {
                y -= 1;
                new_top.1 -= 1;
            }
            if self.storing(new_top) {
                self.top.insert((s.0, s.2), y + 1);
            } else {
                self.top.remove(&(s.0, s.2));
            }
        }
    }

    /// The section removals in `markNewInconsistencies`.
    fn remove_pending(&mut self) {
        let gone: Vec<Sec> = self.to_remove.drain().collect();
        for s in &gone {
            self.layers.remove(s);
        }
        if self.sky {
            for &s in &gone {
                self.on_removed(s);
            }
        }
    }

    /// `getLightValue`: what the game reads for a position.
    fn value(&self, p: Pos) -> i32 {
        let mut s = sec(p);
        if !self.sky {
            return self.layers.get(&s).map_or(0, |l| l[idx(p)] as i32);
        }
        let top = self.top_of(s.0, s.2);
        if top == self.lowest || s.1 >= top {
            return 15;
        }
        if let Some(l) = self.layers.get(&s) {
            return l[idx(p)] as i32;
        }
        // Nothing is stored below the lowest section, so the search can start there.
        s.1 = s.1.max(self.lowest - 1);
        loop {
            s.1 += 1;
            if s.1 >= top {
                return 15;
            }
            if let Some(l) = self.layers.get(&s) {
                return l[index(p.x, 0, p.z)] as i32;
            }
        }
    }
}

/// What the engines read of the world.
struct Ctx<'a> {
    p: &'a Props,
    w: &'a Blocks,
    /// `ChunkSkyLightSources` of every column: the lowest y that is a sky source.
    sources: &'a FxMap<(i32, i32), i32>,
}

impl Ctx<'_> {
    /// `LightEngine.getState`: the chunk's block, air outside the build height.
    fn state(&self, p: Pos) -> StateId {
        if p.y < self.w.min_y() || p.y > self.w.max_y() { self.p.air } else { self.w.get(p) }
    }

    /// `SkyLightEngine.getLowestSourceY`; every chunk is loaded.
    fn lowest_source_y(&self, x: i32, z: i32) -> i32 {
        self.sources.get(&(x, z)).copied().unwrap_or(i32::MIN)
    }
}

/// One light engine: `BlockLightEngine`, or `SkyLightEngine` when its storage is the sky's.
#[derive(Clone)]
struct Engine {
    st: Storage,
    /// `blockNodesToCheck`, in the order the blocks changed.
    check: Vec<Pos>,
    checked: FxSet<Pos>,
    decrease: VecDeque<(Pos, u64)>,
    increase: VecDeque<(Pos, u64)>,
}

/// `SkyLightEngine.REMOVE_TOP_SKY_SOURCE_ENTRY`.
fn remove_top_sky_source() -> u64 {
    entry::decrease_all_directions(15)
}

/// `SkyLightEngine.REMOVE_SKY_SOURCE_ENTRY`.
fn remove_sky_source() -> u64 {
    entry::decrease_skip_one_direction(15, Dir::Up)
}

/// `SkyLightEngine.ADD_SKY_SOURCE_ENTRY`.
fn add_sky_source() -> u64 {
    entry::increase_skip_one_direction(15, false, Dir::Up)
}

impl Engine {
    fn new(sky: bool) -> Engine {
        Engine {
            st: Storage::new(sky),
            check: Vec::new(),
            checked: FxSet::default(),
            decrease: VecDeque::new(),
            increase: VecDeque::new(),
        }
    }

    /// `checkBlock`.
    fn check_block(&mut self, p: Pos) {
        if self.checked.insert(p) {
            self.check.push(p);
        }
    }

    /// `runLightUpdates`.
    fn run(&mut self, c: &Ctx) -> u64 {
        let mut steps = 0;
        let check = std::mem::take(&mut self.check);
        self.checked.clear();
        for p in check {
            if self.st.sky {
                self.check_sky(c, p);
            } else {
                self.check_light(c, p);
            }
        }
        while let Some((from, data)) = self.decrease.pop_front() {
            steps += 1;
            self.propagate_decrease(c, from, data);
        }
        while let Some((from, data)) = self.increase.pop_front() {
            steps += 1;
            let mut level = self.st.get(from);
            let target = entry::level(data);
            if entry::is_increase_from_emission(data) && level < target {
                self.st.set(from, target);
                level = target;
            }
            if level == target {
                self.propagate_increase(c, from, data, level);
            }
        }
        self.st.remove_pending();
        steps
    }

    /// `BlockLightEngine.getEmission`; light is on everywhere.
    fn emission(c: &Ctx, s: StateId) -> i32 {
        c.p.emission(s)
    }

    /// `BlockLightEngine.checkNode`.
    fn check_light(&mut self, c: &Ctx, p: Pos) {
        if !self.st.storing(sec(p)) {
            return;
        }
        let state = c.state(p);
        let emission = Self::emission(c, state);
        let old = self.st.get(p);
        if emission < old {
            self.st.set(p, 0);
            self.decrease.push_back((p, entry::decrease_all_directions(old)));
        } else {
            self.decrease.push_back((p, entry::pull_light_in()));
        }
        if emission > 0 {
            self.increase.push_back((p, entry::increase_light_from_emission(emission, c.p.empty_shape(state))));
        }
    }

    /// `SkyLightEngine.checkNode`.
    fn check_sky(&mut self, c: &Ctx, p: Pos) {
        let lowest = c.lowest_source_y(p.x, p.z);
        if lowest != i32::MAX {
            self.update_sources_in_column(c, p.x, p.z, lowest);
        }
        if self.st.storing(sec(p)) {
            if p.y >= lowest {
                self.decrease.push_back((p, remove_sky_source()));
                self.increase.push_back((p, add_sky_source()));
            } else {
                let old = self.st.get(p);
                if old > 0 {
                    self.st.set(p, 0);
                    self.decrease.push_back((p, entry::decrease_all_directions(old)));
                } else {
                    self.decrease.push_back((p, entry::pull_light_in()));
                }
            }
        }
    }

    /// `SkyLightEngine.updateSourcesInColumn`.
    fn update_sources_in_column(&mut self, c: &Ctx, x: i32, z: i32, lowest: i32) {
        let bottom = block_of(self.st.lowest);
        self.remove_sources_below(x, z, lowest, bottom);
        self.add_sources_above(c, x, z, lowest, bottom);
    }

    /// `SkyLightEngine.removeSourcesBelow`.
    fn remove_sources_below(&mut self, x: i32, z: i32, lowest: i32, bottom: i32) {
        if lowest <= bottom {
            return;
        }
        let start = lowest - 1;
        let mut sy = start >> 4;
        while self.st.has_data_at_or_below(sy) {
            if self.st.storing((x >> 4, sy, z >> 4)) {
                let sbottom = block_of(sy);
                let mut y = (sbottom + 15).min(start);
                while y >= sbottom {
                    let p = Pos::new(x, y, z);
                    if self.st.get(p) != 15 {
                        return;
                    }
                    self.st.set(p, 0);
                    let e = if y == lowest - 1 { remove_top_sky_source() } else { remove_sky_source() };
                    self.decrease.push_back((p, e));
                    y -= 1;
                }
            }
            sy -= 1;
        }
    }

    /// `SkyLightEngine.addSourcesAbove`.
    fn add_sources_above(&mut self, c: &Ctx, x: i32, z: i32, lowest: i32, bottom: i32) {
        let neighbor_lowest = (c.lowest_source_y(x - 1, z).max(c.lowest_source_y(x + 1, z)))
            .max(c.lowest_source_y(x, z - 1).max(c.lowest_source_y(x, z + 1)));
        let start = lowest.max(bottom);
        let mut s = (x >> 4, start >> 4, z >> 4);
        while !self.st.is_above_data(s) {
            if self.st.storing(s) {
                let sbottom = block_of(s.1);
                for y in sbottom.max(start)..=sbottom + 15 {
                    let p = Pos::new(x, y, z);
                    if self.st.get(p) == 15 {
                        return;
                    }
                    self.st.set(p, 15);
                    if y < neighbor_lowest || y == lowest {
                        self.increase.push_back((p, add_sky_source()));
                    }
                }
            }
            s.1 += 1;
        }
    }

    /// `propagateIncrease` of either engine.
    fn propagate_increase(&mut self, c: &Ctx, from: Pos, data: u64, level: i32) {
        let mut from_state = None;
        let empty_below = if self.st.sky { self.count_empty_sections_below_if_at_border(from) } else { 0 };
        for d in Dir::ALL {
            if !entry::should_propagate(data, d) {
                continue;
            }
            let to = from.offset(d);
            if !self.st.storing(sec(to)) {
                continue;
            }
            let to_level = self.st.get(to);
            if level - 1 <= to_level {
                continue;
            }
            let to_state = c.state(to);
            let new = level - c.p.opacity(to_state);
            if new <= to_level {
                continue;
            }
            let fs = *from_state
                .get_or_insert_with(|| if entry::is_from_empty_shape(data) { c.p.air } else { c.state(from) });
            if !c.p.shape_occludes(fs, to_state, d) {
                self.st.set(to, new);
                if new > 1 {
                    let e = entry::increase_skip_one_direction(new, c.p.empty_shape(to_state), d.opposite());
                    self.increase.push_back((to, e));
                }
                if self.st.sky {
                    self.propagate_from_empty_sections(to, d, new, true, empty_below);
                }
            }
        }
    }

    /// `propagateDecrease` of either engine.
    fn propagate_decrease(&mut self, c: &Ctx, from: Pos, data: u64) {
        let empty_below = if self.st.sky { self.count_empty_sections_below_if_at_border(from) } else { 0 };
        let old_from = entry::level(data);
        for d in Dir::ALL {
            if !entry::should_propagate(data, d) {
                continue;
            }
            let to = from.offset(d);
            if !self.st.storing(sec(to)) {
                continue;
            }
            let to_level = self.st.get(to);
            if to_level == 0 {
                continue;
            }
            if to_level < old_from {
                if self.st.sky {
                    self.st.set(to, 0);
                    self.decrease.push_back((to, entry::decrease_skip_one_direction(to_level, d.opposite())));
                    self.propagate_from_empty_sections(to, d, to_level, false, empty_below);
                } else {
                    let to_state = c.state(to);
                    let emission = Self::emission(c, to_state);
                    self.st.set(to, 0);
                    if emission < to_level {
                        self.decrease.push_back((to, entry::decrease_skip_one_direction(to_level, d.opposite())));
                    }
                    if emission > 0 {
                        let e = entry::increase_light_from_emission(emission, c.p.empty_shape(to_state));
                        self.increase.push_back((to, e));
                    }
                }
            } else {
                self.increase.push_back((to, entry::increase_only_one_direction(to_level, false, d.opposite())));
            }
        }
    }

    /// `SkyLightEngine.countEmptySectionsBelowIfAtBorder`.
    fn count_empty_sections_below_if_at_border(&self, p: Pos) -> i32 {
        if p.y & 15 != 0 {
            return 0;
        }
        let (lx, lz) = (p.x & 15, p.z & 15);
        if lx != 0 && lx != 15 && lz != 0 && lz != 15 {
            return 0;
        }
        let (sx, sy, sz) = sec(p);
        let mut n = 0;
        while !self.st.storing((sx, sy - n - 1, sz)) && self.st.has_data_at_or_below(sy - n - 1) {
            n += 1;
        }
        n
    }

    /// `SkyLightEngine.propagateFromEmptySections`.
    fn propagate_from_empty_sections(&mut self, to: Pos, d: Dir, level: i32, increase: bool, empty_below: i32) {
        if empty_below == 0 {
            return;
        }
        let (lx, lz) = (to.x & 15, to.z & 15);
        let crossed = match d {
            Dir::North => lz == 15,
            Dir::South => lz == 0,
            Dir::West => lx == 15,
            Dir::East => lx == 0,
            _ => false,
        };
        if !crossed {
            return;
        }
        let (sx, sz) = (to.x >> 4, to.z >> 4);
        let mut sy = (to.y >> 4) - 1;
        let bottom = sy - empty_below + 1;
        while sy >= bottom {
            if self.st.storing((sx, sy, sz)) {
                let min_y = block_of(sy);
                for ly in (0..16).rev() {
                    let p = Pos::new(to.x, min_y + ly, to.z);
                    if increase {
                        self.st.set(p, level);
                        if level > 1 {
                            self.increase.push_back((p, entry::increase_skip_one_direction(level, true, d.opposite())));
                        }
                    } else {
                        self.st.set(p, 0);
                        self.decrease.push_back((p, entry::decrease_skip_one_direction(level, d.opposite())));
                    }
                }
            }
            sy -= 1;
        }
    }
}

/// The light engines of one simulated world, with the block changes they have yet to see.
#[derive(Clone)]
pub(crate) struct Light {
    props: Arc<Props>,
    /// Whether light has been asked for yet; until then nothing is logged or lit.
    on: bool,
    /// Non-air blocks per section, for `LevelChunkSection.hasOnlyAir`.
    counts: FxMap<Sec, u16>,
    /// The lowest sky source of each column that has ever held a block, as `ChunkSkyLightSources`.
    sources: FxMap<(i32, i32), i32>,
    block: Engine,
    sky: Engine,
    /// `DimensionType.hasSkyLight`: without it there is no sky engine, and sky light reads 0.
    has_skylight: bool,
}

impl Light {
    pub(crate) fn new(data: &GameData, air: StateId, has_skylight: bool) -> Light {
        Light {
            props: Arc::new(Props::new(data, air)),
            on: false,
            counts: FxMap::default(),
            sources: FxMap::default(),
            block: Engine::new(false),
            sky: Engine::new(true),
            has_skylight,
        }
    }

    /// Runs every block change the engines have not seen yet.
    fn update(&mut self, w: &Blocks) {
        let changes = if self.on {
            w.take_log()
        } else {
            self.on = true;
            w.set_logging(true);
            Light::whole(w, self.props.air)
        };
        self.apply(changes, w);
    }

    /// Every block of `w` as a change from air, the way the first question lights a world.
    pub(crate) fn whole(w: &Blocks, air: StateId) -> Vec<(Pos, StateId, StateId)> {
        let mut all: Vec<(Pos, StateId)> = w.iter().collect();
        all.sort_by_key(|&(p, _)| (p.y, p.z, p.x));
        all.into_iter().map(|(p, s)| (p, air, s)).collect()
    }

    /// Whether the light engines look again when `new` takes the place of `old`.
    pub(crate) fn differs(&self, old: StateId, new: StateId) -> bool {
        self.props.different(old, new)
    }

    /// Runs `changes` of `w`, already made there; returns how many queue entries it took.
    pub(crate) fn apply(&mut self, changes: Vec<(Pos, StateId, StateId)>, w: &Blocks) -> u64 {
        if changes.is_empty() {
            return 0;
        }
        let props = self.props.clone();
        let mut columns: Vec<(i32, i32)> = Vec::new();
        let mut seen: FxSet<(i32, i32)> = FxSet::default();
        for (p, old, new) in changes {
            // `LevelChunk.setBlockState`: section emptiness, then the light check.
            let (old_air, new_air) = (props.get(old).air, props.get(new).air);
            if old_air != new_air {
                let s = sec(p);
                let count = self.counts.entry(s).or_insert(0);
                let was_empty = *count == 0;
                if new_air {
                    *count -= 1;
                } else {
                    *count += 1;
                }
                let is_empty = *count == 0;
                if is_empty {
                    self.counts.remove(&s);
                }
                if was_empty != is_empty {
                    self.block.st.update_section_status(s, is_empty);
                    if self.has_skylight {
                        self.sky.st.update_section_status(s, is_empty);
                    }
                }
            }
            if props.different(old, new) {
                if seen.insert((p.x, p.z)) {
                    columns.push((p.x, p.z));
                }
                self.block.check_block(p);
                if self.has_skylight {
                    self.sky.check_block(p);
                }
            }
        }
        if !self.has_skylight {
            columns.clear();
        }
        for (x, z) in columns {
            let y = lowest_source_y(&props, w, x, z);
            if y == i32::MIN {
                self.sources.remove(&(x, z));
            } else {
                self.sources.insert((x, z), y);
            }
        }
        let c = Ctx { p: &props, w, sources: &self.sources };
        let mut steps = self.block.run(&c);
        if self.has_skylight {
            steps += self.sky.run(&c);
        }
        steps
    }
}

/// The lowest sky source of a column, as `ChunkSkyLightSources` keeps it: the top of the highest
/// edge between two blocks that light cannot pass straight down, or `i32::MIN` when there is none.
/// This is `findLowestSourceY`; `update`, for a block set in a running world, also sees the edge
/// under the lowest layer, which changes only the light below the world.
fn lowest_source_y(p: &Props, w: &Blocks, x: i32, z: i32) -> i32 {
    let mut top = p.air;
    for y in (w.min_y()..=w.max_y()).rev() {
        let bottom = w.get(Pos::new(x, y, z));
        if p.edge_occluded(top, bottom) {
            return y + 1;
        }
        top = bottom;
    }
    i32::MIN
}

impl Sim {
    /// Runs the light updates the block changes so far call for, as the game does at the end of
    /// a tick. The light readers run it themselves.
    pub fn update_light(&self) {
        self.light.borrow_mut().update(&self.world);
    }

    /// Runs the light updates, and gives the chunks whose light they touched
    /// (`LightChunkGetter.onLightUpdate`).
    pub(crate) fn light_changes(&mut self) -> Vec<(i32, i32)> {
        let light = self.light.get_mut();
        for st in [&mut light.block.st, &mut light.sky.st] {
            st.affected.get_or_insert_default();
        }
        light.update(&self.world);
        let mut all: Vec<(i32, i32)> = Vec::new();
        for st in [&mut light.block.st, &mut light.sky.st] {
            all.extend(st.affected.replace(FxSet::default()).unwrap_or_default());
        }
        all.sort_unstable();
        all.dedup();
        all
    }

    /// Lights the changes logged so far if there are many, so the log stays small.
    pub(crate) fn bound_light_log(&self) {
        if self.world.log_len() > LOG_LIMIT {
            self.update_light();
        }
    }

    /// The block light at `pos`: `getBrightness(LightLayer.BLOCK, pos)`.
    pub fn block_light(&self, pos: Pos) -> i32 {
        self.update_light();
        self.light.borrow().block.st.value(pos)
    }

    /// The sky light at `pos`: `getBrightness(LightLayer.SKY, pos)`, 0 in a dimension without sky
    /// light, whose `LevelLightEngine` has no sky engine.
    pub fn sky_light(&self, pos: Pos) -> i32 {
        if !self.dimension_type().has_skylight {
            return 0;
        }
        self.update_light();
        let light = self.light.borrow();
        if light.has_skylight { light.sky.st.value(pos) } else { 0 }
    }

    /// `Level.getRawBrightness`: the brighter of the block light and the sky light less
    /// `sky_darken` (`Level.getSkyDarken`, 0 at noon and 11 at midnight in clear weather).
    pub fn raw_brightness(&self, pos: Pos, sky_darken: i32) -> i32 {
        let sky = self.sky_light(pos) - sky_darken;
        let block = self.block_light(pos);
        block.max(sky)
    }

    /// `LightEngine.getLightDampeningInto(from, to, direction, to.getLightDampening())`: 16 when
    /// the two shapes together close the face between them, else how much `to` dims light.
    pub(crate) fn light_dampening_into(&self, from: StateId, to: StateId, d: rdk_core::Dir) -> i32 {
        let light = self.light.borrow();
        let p = &light.props;
        let simple = p.get(to).dampening as i32;
        if p.empty_shape(from) && p.empty_shape(to) || !p.shape_occludes(from, to, d) { simple } else { 16 }
    }

    /// `BlockAndLightGetter.canSeeSky`: whether the sky light at `pos` is 15.
    pub fn can_see_sky(&self, pos: Pos) -> bool {
        self.sky_light(pos) >= 15
    }
}

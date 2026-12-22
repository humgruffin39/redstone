//! Structure blocks and the templates they save and place: `StructureBlockEntity`,
//! `StructureTemplate` with its `placeInWorld`, and `StructureTemplateManager`.
//!
//! The block entity keeps its fields in its saved tag, as `StructureBlockEntity.saveAdditional`
//! writes them. The world's own structures are what was saved here and what
//! [`Sim::add_structure`] was given (a `.nbt` file's root); those in the game's jar and in data
//! packs are not in the game data, so loading one of them does nothing and is noted.

use crate::Sim;
use crate::entity::EntityKind;
use crate::fluids::Fluid;
use crate::level::flag;
use crate::load::{Input, Map, number};
use crate::random::LegacyRandom;
use rdk_core::data::StateId;
use rdk_core::nbt::Nbt;
use rdk_core::transform::{Mirror, Rotation, mirror_state, rotate_state};
use rdk_core::{Dir, Pos};
use std::collections::{HashMap, HashSet};

/// `StructureTemplate.StructureBlockInfo`.
#[derive(Clone, Debug)]
struct BlockInfo {
    pos: Pos,
    state: StateId,
    nbt: Option<Map>,
}

/// `StructureTemplate.StructureEntityInfo`.
#[derive(Clone, Debug)]
struct EntityInfo {
    pos: [f64; 3],
    block_pos: Pos,
    nbt: Map,
}

/// `StructureTemplate`.
#[derive(Clone, Debug)]
pub(crate) struct Template {
    palettes: Vec<Vec<BlockInfo>>,
    entities: Vec<EntityInfo>,
    size: Pos,
    author: String,
}

impl Default for Template {
    fn default() -> Template {
        Template { palettes: Vec::new(), entities: Vec::new(), size: Pos::new(0, 0, 0), author: "?".into() }
    }
}

/// `StructureTemplateManager`: the templates in memory and the world's saved ones.
#[derive(Clone, Default)]
pub(crate) struct Structures {
    repository: HashMap<String, Template>,
    saved: HashMap<String, Template>,
}

/// `StructurePlaceSettings`, as far as a structure block sets it.
#[derive(Clone, Default)]
struct Settings {
    mirror: Mirror,
    rotation: Rotation,
    ignore_entities: bool,
    known_shape: bool,
    /// `BlockRotProcessor`'s integrity and the generator it and the palette draw from.
    rot: Option<(f32, LegacyRandom)>,
}

/// What a structure block's screen asks for (`StructureBlockEntity.UpdateType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StructureUpdate {
    Data,
    Save,
    Load,
    Scan,
}

/// The blocks whose `hasDynamicShape` is true.
fn dynamic_shape(id: &str) -> bool {
    matches!(
        id.trim_start_matches("minecraft:"),
        "moving_piston" | "bamboo" | "scaffolding" | "powder_snow" | "pointed_dripstone" | "sulfur_spike"
    ) || id.ends_with("shulker_box")
}

/// `StructureTemplate.transform(BlockPos, ...)` about the origin.
fn transform(p: Pos, mirror: Mirror, rotation: Rotation) -> Pos {
    rotation.pos(mirror.pos(p))
}

/// `StructureTemplate.transform(Vec3, ...)` about the origin: a point within its block.
fn transform_point(p: [f64; 3], mirror: Mirror, rotation: Rotation) -> [f64; 3] {
    let [mut x, y, mut z] = p;
    match mirror {
        Mirror::Z => z = 1.0 - z,
        Mirror::X => x = 1.0 - x,
        Mirror::None => {}
    }
    match rotation {
        Rotation::Ccw90 => [z, y, 1.0 - x],
        Rotation::Cw90 => [1.0 - z, y, x],
        Rotation::Cw180 => [1.0 - x, y, 1.0 - z],
        Rotation::None => [x, y, z],
    }
}

/// `Mirror.getRotation`: half a turn when the direction is along the mirrored axis.
fn mirror_rotation(m: Mirror, d: Dir) -> Rotation {
    if m.dir(d) != d { Rotation::Cw180 } else { Rotation::None }
}

/// `Identifier.tryParse`, with its namespace; `None` when it is no identifier.
fn identifier(name: &str) -> Option<String> {
    if name.is_empty() {
        return None;
    }
    let (ns, path) = name.split_once(':').unwrap_or(("minecraft", name));
    let ns = if ns.is_empty() { "minecraft" } else { ns };
    let ok = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '.');
    (ns.chars().all(ok) && path.chars().all(|c| ok(c) || c == '/')).then(|| format!("{ns}:{path}"))
}

fn ints(v: Option<&Nbt>) -> Pos {
    let at = |k: usize| match v {
        Some(Nbt::List(l)) => l.get(k).and_then(crate::load::int).unwrap_or(0),
        Some(Nbt::IntArray(a)) => a.get(k).copied().unwrap_or(0),
        _ => 0,
    };
    Pos::new(at(0), at(1), at(2))
}

fn int_list(p: Pos) -> Nbt {
    Nbt::List(vec![Nbt::Int(p.x), Nbt::Int(p.y), Nbt::Int(p.z)])
}

fn list<'a>(m: &'a Map, k: &str) -> &'a [Nbt] {
    match m.get(k) {
        Some(Nbt::List(l)) => l,
        _ => &[],
    }
}

/// `StructureBlockEntity.loadAdditional` keeps the corner within 48 blocks and the size to 48; a
/// scan or a structure's own size may go past that until the block is next loaded.
pub(crate) fn clamp_area(tag: &mut Nbt) {
    let Nbt::Compound(m) = tag else { return };
    for (k, low) in [("posX", -48), ("posY", -48), ("posZ", -48), ("sizeX", 0), ("sizeY", 0), ("sizeZ", 0)] {
        if let Some(n) = Input(m).int(k) {
            m.insert(k.into(), Nbt::Int(n.clamp(low, 48)));
        }
    }
}

impl Sim {
    /// Puts a structure among the world's saved ones under `name`, from the root of its `.nbt`
    /// file (`StructureTemplate.load`). False when the name or the file is no structure's.
    pub fn add_structure(&mut self, name: &str, root: &Nbt) -> bool {
        let (Some(id), Nbt::Compound(m)) = (identifier(name), root) else { return false };
        let t = self.load_template(m);
        self.structures.repository.remove(&id);
        self.structures.saved.insert(id, t);
        true
    }

    /// The structure a structure block of this name would load, as its `.nbt` file's root
    /// (`StructureTemplate.save`).
    pub fn structure(&self, name: &str) -> Option<Nbt> {
        let id = identifier(name)?;
        let t = self.structures.repository.get(&id).or_else(|| self.structures.saved.get(&id))?;
        Some(self.save_template(t))
    }

    /// `StructureTemplateManager.get`.
    fn structure_template(&mut self, id: &str) -> Option<Template> {
        if let Some(t) = self.structures.repository.get(id) {
            return Some(t.clone());
        }
        let t = self.structures.saved.get(id)?.clone();
        self.structures.repository.insert(id.to_string(), t.clone());
        Some(t)
    }

    /// `StructureTemplate.addToLists` and `buildInfoList`: whole blocks first, then the others,
    /// then those with a block entity, each from the bottom up.
    fn block_info_list(&self, infos: impl Iterator<Item = BlockInfo>) -> Vec<BlockInfo> {
        let mut out: Vec<(u8, BlockInfo)> = infos
            .map(|b| {
                let full = || {
                    let boxes = self.p.data.boxes(b.state);
                    !dynamic_shape(&self.p.info(b.state).id) && boxes == [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]]
                };
                (if b.nbt.is_some() { 2 } else if full() { 0 } else { 1 }, b)
            })
            .collect();
        out.sort_by_key(|(list, b)| (*list, b.pos.y, b.pos.x, b.pos.z));
        out.into_iter().map(|(_, b)| b).collect()
    }

    /// `StructureTemplate.load`.
    fn load_template(&self, m: &Map) -> Template {
        let palettes: Vec<&[Nbt]> = match m.get("palettes") {
            Some(Nbt::List(l)) => l.iter().map(|p| if let Nbt::List(p) = p { p.as_slice() } else { &[] }).collect(),
            _ => vec![list(m, "palette")],
        };
        let air = self.air();
        let blocks = list(m, "blocks");
        let read = |palette: &[Nbt]| {
            // `NbtUtils.readBlockState`: air for a block that does not exist.
            let states: Vec<StateId> = palette.iter().map(|s| self.state_from_nbt(s).unwrap_or(air)).collect();
            self.block_info_list(blocks.iter().filter_map(|b| {
                let Nbt::Compound(b) = b else { return None };
                let nbt = if let Some(Nbt::Compound(n)) = b.get("nbt") { Some(n.clone()) } else { None };
                let state = Input(b).int_or("state", 0);
                let state = usize::try_from(state).ok().and_then(|k| states.get(k)).copied().unwrap_or(air);
                Some(BlockInfo { pos: ints(b.get("pos")), state, nbt })
            }))
        };
        let entities = list(m, "entities").iter().filter_map(|e| {
            let Nbt::Compound(e) = e else { return None };
            let Some(Nbt::Compound(nbt)) = e.get("nbt") else { return None };
            let p = list(e, "pos");
            let at = |k: usize| p.get(k).and_then(number).unwrap_or(0.0);
            Some(EntityInfo { pos: [at(0), at(1), at(2)], block_pos: ints(e.get("blockPos")), nbt: nbt.clone() })
        });
        Template {
            palettes: palettes.into_iter().map(read).collect(),
            entities: entities.collect(),
            size: ints(m.get("size")),
            // The file does not hold it.
            author: "?".into(),
        }
    }

    /// `StructureTemplate.save`.
    fn save_template(&self, t: &Template) -> Nbt {
        let mut m = Map::new();
        let mut palettes: Vec<Vec<StateId>> = vec![Vec::new(); t.palettes.len().max(1)];
        let mut blocks = Vec::new();
        for (i, b) in t.palettes.first().into_iter().flatten().enumerate() {
            let id = palettes[0].iter().position(|s| *s == b.state).unwrap_or_else(|| {
                palettes[0].push(b.state);
                palettes[0].len() - 1
            });
            let mut tag = Map::from([("pos".into(), int_list(b.pos)), ("state".into(), Nbt::Int(id as i32))]);
            if let Some(n) = &b.nbt {
                tag.insert("nbt".into(), Nbt::Compound(n.clone()));
            }
            blocks.push(Nbt::Compound(tag));
            for p in 1..t.palettes.len() {
                let air = self.air();
                if palettes[p].len() <= id {
                    palettes[p].resize(id + 1, air);
                }
                palettes[p][id] = t.palettes[p].get(i).map_or(air, |b| b.state);
            }
        }
        // `NbtUtils.writeBlockState`: always a compound.
        let entry = |s: &StateId| match self.saved_state(*s) {
            Nbt::String(id) => {
                let state = self.p.data.to_state(*s);
                let mut m = Map::from([("id".to_string(), Nbt::String(id))]);
                if !state.props.is_empty() {
                    let props = state.props.iter().map(|(k, v)| (k.clone(), Nbt::String(v.clone())));
                    m.insert("properties".into(), Nbt::Compound(props.collect()));
                }
                Nbt::Compound(m)
            }
            v => v,
        };
        let mut lists: Vec<Nbt> = palettes.iter().map(|p| Nbt::List(p.iter().map(entry).collect())).collect();
        if lists.len() == 1 {
            m.insert("palette".into(), lists.remove(0));
        } else {
            m.insert("palettes".into(), Nbt::List(lists));
        }
        m.insert("blocks".into(), Nbt::List(blocks));
        let entities = t.entities.iter().map(|e| {
            Nbt::Compound(Map::from([
                ("pos".into(), crate::saved::vec3(e.pos)),
                ("blockPos".into(), int_list(e.block_pos)),
                ("nbt".into(), Nbt::Compound(e.nbt.clone())),
            ]))
        });
        m.insert("entities".into(), Nbt::List(entities.collect()));
        m.insert("size".into(), int_list(t.size));
        m.insert("DataVersion".into(), Nbt::Int(5023));
        Nbt::Compound(m)
    }

    /// `StructureTemplate.fillFromWorld`, leaving structure voids out.
    fn fill_template(&mut self, t: &mut Template, at: Pos, size: Pos, entities: bool) {
        if size.x < 1 || size.y < 1 || size.z < 1 {
            return;
        }
        t.size = size;
        let max = Pos::new(at.x + size.x - 1, at.y + size.y - 1, at.z + size.z - 1);
        let mut infos = Vec::new();
        for y in at.y..=max.y {
            for z in at.z..=max.z {
                for x in at.x..=max.x {
                    let p = Pos::new(x, y, z);
                    let state = self.get(p);
                    if self.p.info(state).id == "minecraft:structure_void" {
                        continue;
                    }
                    let nbt = self.bes.get(p).map(|be| {
                        let mut m = self.saved_block_entity_data(be, state);
                        m.insert("id".into(), Nbt::String(self.block_entity_type(state)));
                        m
                    });
                    infos.push(BlockInfo { pos: p - at, state, nbt });
                }
            }
        }
        t.palettes = vec![self.block_info_list(infos.into_iter())];
        t.entities.clear();
        if !entities {
            return;
        }
        let area = [
            at.x as f64,
            at.y as f64,
            at.z as f64,
            max.x as f64 + 1.0,
            max.y as f64 + 1.0,
            max.z as f64 + 1.0,
        ];
        for i in self.entities_in(&area, |_| true) {
            if self.is_player(i) {
                continue;
            }
            let p = self.entities[i].pos;
            let pos = [p[0] - at.x as f64, p[1] - at.y as f64, p[2] - at.z as f64];
            let mut block_pos = Pos::new(pos[0].floor() as i32, pos[1].floor() as i32, pos[2].floor() as i32);
            if let EntityKind::Attached(a) = &self.entities[i].kind
                && matches!(a.kind, crate::attached::AttachedKind::Painting { .. })
            {
                block_pos = a.pos - at;
            }
            // `Entity.save` writes nothing for a passenger, which its vehicle saves, or for a
            // type that is never saved: such an entry makes no entity.
            let mut nbt = Map::new();
            let id = self.entity_type_id(i);
            if self.entities[i].vehicle.is_none()
                && !crate::living::NOT_SAVED.contains(&&*id)
                && let Nbt::Compound(m) = self.saved_entity(i)
            {
                nbt = m;
                nbt.insert("id".into(), Nbt::String(id));
            }
            t.entities.push(EntityInfo { pos, block_pos, nbt });
        }
    }

    /// `BlockState.rotate`, by the block's own class.
    pub(crate) fn state_rotated(&self, s: StateId, rot: Rotation) -> StateId {
        let info = self.p.info(s);
        // `BlockBehaviour.rotate`: neither class turns its sides.
        if rot == Rotation::None || info.is_a("BaseFireBlock") || info.is_a("ChorusPlantBlock") {
            return s;
        }
        self.p.data.id_of(&rotate_state(&self.p.data.to_state(s), rot)).unwrap_or(s)
    }

    /// `BlockState.mirror`, by the block's own class.
    pub(crate) fn state_mirrored(&self, s: StateId, mirror: Mirror) -> StateId {
        let info = self.p.info(s);
        // `BlockBehaviour.mirror`: these classes keep their state.
        if mirror == Mirror::None
            || info.is_a("BaseFireBlock")
            || info.is_a("ChorusPlantBlock")
            || info.is_a("AnvilBlock")
        {
            return s;
        }
        let facing = self.p.data.get(s, "facing").and_then(Dir::parse);
        let turned = facing.map(|f| self.state_rotated(s, mirror_rotation(mirror, f)));
        match turned {
            // `ChestBlock.mirror` leaves the side of a double chest as it is.
            Some(t) if info.is_a("ChestBlock") => return t,
            // `DoorBlock.mirror` always moves the hinge over.
            Some(t) if info.is_a("DoorBlock") => {
                let other = if self.p.data.get(t, "hinge") == Some("left") { "right" } else { "left" };
                return self.p.data.with(t, "hinge", other);
            }
            // `StairBlock.mirror`: from front to back an inner corner keeps its side.
            Some(t) if info.is_a("StairBlock") && mirror == Mirror::X => {
                let turns = facing.is_some_and(|f| mirror.dir(f) != f);
                return match self.p.data.get(s, "shape") {
                    Some("outer_left") if turns => self.p.data.with(t, "shape", "outer_right"),
                    Some("outer_right") if turns => self.p.data.with(t, "shape", "outer_left"),
                    _ => t,
                };
            }
            _ => {}
        }
        self.p.data.id_of(&mirror_state(&self.p.data.to_state(s), mirror)).unwrap_or(s)
    }

    /// `StructureTemplate.placeInWorld`.
    fn place_template(&mut self, t: &Template, at: Pos, mut set: Settings, mut random: LegacyRandom, mode: u32) -> bool {
        if t.palettes.is_empty() {
            return false;
        }
        // RANDOM: `getRandomPalette`: `nextInt(palettes)` on the settings' generator, or on one
        // seeded from the place.
        let n = t.palettes.len() as i32;
        let k = match &mut set.rot {
            Some((_, r)) => r.next_int(n),
            None => LegacyRandom::new(crate::random::position_seed(at.x, at.y, at.z)).next_int(n),
        };
        let blocks = &t.palettes[k as usize];
        if (blocks.is_empty() && (set.ignore_entities || t.entities.is_empty()))
            || t.size.x < 1
            || t.size.y < 1
            || t.size.z < 1
        {
            return false;
        }
        // `processBlockInfos`.
        let mut infos = Vec::with_capacity(blocks.len());
        for b in blocks {
            // RANDOM: `BlockRotProcessor`: `random.nextFloat() <= integrity` keeps the block.
            if let Some((integrity, r)) = &mut set.rot
                && r.next_float() > *integrity
            {
                continue;
            }
            infos.push(BlockInfo { pos: transform(b.pos, set.mirror, set.rotation) + at, ..b.clone() });
        }
        let barrier = self.default_by_id("minecraft:barrier");
        let mut to_fill: Vec<Pos> = Vec::new();
        let mut locked: HashSet<Pos> = HashSet::new();
        let mut placed: Vec<(Pos, bool)> = Vec::new();
        for b in infos {
            let pos = b.pos;
            let before = self.fluid_at(pos);
            let state = self.state_rotated(self.state_mirrored(b.state, set.mirror), set.rotation);
            let has_nbt = b.nbt.is_some();
            if let Some(barrier) = barrier.filter(|_| has_nbt) {
                let quiet = flag::SKIP_ON_PLACE
                    | flag::SKIP_BLOCK_ENTITY_SIDEEFFECTS
                    | flag::SUPPRESS_DROPS
                    | flag::KNOWN_SHAPE
                    | flag::INVISIBLE;
                self.set_block(pos, barrier, quiet);
            }
            if !self.set_block(pos, state, mode) {
                continue;
            }
            placed.push((pos, has_nbt));
            if let Some(mut nbt) = b.nbt
                && self.bes.get(pos).is_some()
            {
                if self.randomizable_container(self.get(pos)) {
                    // RANDOM: a new seed for the container's loot table, drawn whether or not it
                    // has one.
                    let seed = random.next_long();
                    if nbt.contains_key("LootTable") {
                        nbt.insert("LootTableSeed".into(), Nbt::Long(seed));
                    }
                }
                self.load_block_entity_placed(pos, nbt);
            }
            if self.fluid(state).is_some_and(|f| f.source) {
                locked.insert(pos);
            } else if self.p.info(state).is_a("LiquidBlockContainer") {
                if let Some(f) = before {
                    self.place_liquid(pos, state, f);
                }
                if !before.is_some_and(|f| f.source) {
                    to_fill.push(pos);
                }
            }
        }
        // Blocks that can hold water take it from a source beside them that was there before.
        let mut filled = true;
        while filled && !to_fill.is_empty() {
            filled = false;
            let mut k = 0;
            while k < to_fill.len() {
                let pos = to_fill[k];
                let mut take: Option<Fluid> = self.fluid_at(pos);
                for d in [Dir::Up, Dir::North, Dir::East, Dir::South, Dir::West] {
                    if take.is_some_and(|f| f.source) {
                        break;
                    }
                    let n = pos.offset(d);
                    if let Some(f) = self.fluid_at(n).filter(|f| f.source && !locked.contains(&n)) {
                        take = Some(f);
                    }
                }
                let state = self.get(pos);
                match take.filter(|f| f.source && self.p.info(state).is_a("LiquidBlockContainer")) {
                    Some(f) => {
                        self.place_liquid(pos, state, f);
                        filled = true;
                        to_fill.remove(k);
                    }
                    None => k += 1,
                }
            }
        }
        if !placed.is_empty() {
            if !set.known_shape {
                self.update_template_edges(mode, &placed.iter().map(|(p, _)| *p).collect::<Vec<_>>());
            }
            for (pos, has_nbt) in placed {
                if !set.known_shape {
                    let s = self.get(pos);
                    let new = self.update_from_neighbour_shapes(s, pos);
                    if s != new {
                        self.set_block(pos, new, mode & !flag::NEIGHBORS | flag::KNOWN_SHAPE);
                    }
                    self.update_neighbors_at(pos, self.block(new));
                }
                if has_nbt && self.bes.get(pos).is_some() {
                    self.block_entity_changed(pos);
                }
            }
        }
        if !set.ignore_entities {
            for e in &t.entities {
                self.place_template_entity(e, at, set.mirror, set.rotation);
            }
        }
        true
    }

    /// `StructureTemplate.updateShapeAtEdge` over `DiscreteVoxelShape.forAllFaces`: each face
    /// between a placed block and one that was not, along z, then x, then y.
    fn update_template_edges(&mut self, mode: u32, placed: &[Pos]) {
        let full: HashSet<Pos> = placed.iter().copied().collect();
        let range = |f: fn(&Pos) -> i32| {
            let v = placed.iter().map(f);
            (v.clone().min().unwrap_or(0), v.max().unwrap_or(0))
        };
        let (xs, ys, zs) = (range(|p| p.x), range(|p| p.y), range(|p| p.z));
        // `AxisCycle.NONE`, `FORWARD` and `BACKWARD` inverted: the outer, middle and inner axes.
        type At = fn(i32, i32, i32) -> Pos;
        let cycles: [((i32, i32), (i32, i32), (i32, i32), At, Dir, Dir); 3] = [
            (xs, ys, zs, |a, b, c| Pos::new(a, b, c), Dir::North, Dir::South),
            (zs, xs, ys, |a, b, c| Pos::new(b, c, a), Dir::Down, Dir::Up),
            (ys, zs, xs, |a, b, c| Pos::new(c, a, b), Dir::West, Dir::East),
        ];
        for (outer, middle, inner, at, negative, positive) in cycles {
            for a in outer.0..=outer.1 {
                for b in middle.0..=middle.1 {
                    let mut last = false;
                    for c in inner.0..=inner.1 + 1 {
                        let now = c <= inner.1 && full.contains(&at(a, b, c));
                        if !last && now {
                            self.update_edge(mode, at(a, b, c), negative);
                        }
                        if last && !now {
                            self.update_edge(mode, at(a, b, c - 1), positive);
                        }
                        last = now;
                    }
                }
            }
        }
    }

    fn update_edge(&mut self, mode: u32, pos: Pos, d: Dir) {
        let n = pos.offset(d);
        let (s, ns) = (self.get(pos), self.get(n));
        let new = self.update_shape(s, pos, d, n, ns);
        if s != new {
            self.set_block(pos, new, mode & !flag::NEIGHBORS);
        }
        let new_n = self.update_shape(ns, n, d.opposite(), pos, new);
        if ns != new_n {
            self.set_block(n, new_n, mode & !flag::NEIGHBORS);
        }
    }

    /// `StructureTemplate.placeEntities` for one of them. `EntityType.create` makes only the
    /// entity itself: what rode it is not placed.
    fn place_template_entity(&mut self, e: &EntityInfo, at: Pos, mirror: Mirror, rotation: Rotation) {
        let block_pos = transform(e.block_pos, mirror, rotation) + at;
        let rel = transform_point(e.pos, mirror, rotation);
        let pos = [rel[0] + at.x as f64, rel[1] + at.y as f64, rel[2] + at.z as f64];
        let mut tag = e.nbt.clone();
        tag.insert("Pos".into(), crate::saved::vec3(pos));
        tag.remove("UUID");
        tag.remove("Passengers");
        if tag.contains_key("block_pos") {
            tag.insert("block_pos".into(), crate::saved::block_pos(block_pos));
        }
        let Some(uid) = self.load_entity_at(&tag, None) else { return };
        let Some(i) = self.index_of(uid) else { return };
        if let EntityKind::Attached(a) = &mut self.entities[i].kind
            && !matches!(a.kind, crate::attached::AttachedKind::Cushion { .. })
        {
            // `HangingEntity.rotate` and `mirror` turn its direction; a frame or painting turned
            // up or down stays.
            if !matches!(a.kind, crate::attached::AttachedKind::LeashKnot) {
                a.facing = rotation.dir(a.facing);
                a.facing = mirror_rotation(mirror, a.facing).dir(a.facing);
            }
            self.attached_set_pos(i, pos);
            return;
        }
        let y = self.entity_y_rot(i);
        let wrapped = crate::mob::util::wrap_degrees(y);
        let turned = wrapped
            + match rotation {
                Rotation::None => 0.0,
                Rotation::Cw90 => 90.0,
                Rotation::Cw180 => 180.0,
                Rotation::Ccw90 => 270.0,
            };
        let mirrored = match mirror {
            Mirror::None => wrapped,
            Mirror::X => -wrapped,
            Mirror::Z => 180.0 - wrapped,
        };
        let y_rot = turned + (mirrored - y);
        if matches!(self.entities[i].kind, EntityKind::Attached(_)) {
            self.attached_set_pos(i, pos);
        } else {
            self.set_entity_pos(i, pos);
        }
        self.entities[i].old_pos = pos;
        let (_, x_rot) = self.entity_rot(i);
        // `snapTo` and the head and body turns take the sum as it is, past a turn too.
        self.set_entity_rot(i, y_rot, x_rot);
    }

    /// Whether the block's block entity is a `RandomizableContainer`.
    pub(crate) fn randomizable_container(&self, s: StateId) -> bool {
        let info = self.p.info(s);
        ["ChestBlock", "BarrelBlock", "ShulkerBoxBlock", "DispenserBlock", "HopperBlock", "CrafterBlock", "DecoratedPotBlock"]
            .iter()
            .any(|c| info.is_a(c))
    }

    /// `BlockEntity.loadWithComponents` of a block entity already in the level: a structure
    /// block's `updateBlockState` shows the mode it was given, and a command block may start.
    pub(crate) fn load_block_entity_placed(&mut self, pos: Pos, mut tag: Map) {
        for k in ["id", "x", "y", "z"] {
            tag.remove(k);
        }
        let was_auto = self.command_auto(pos);
        self.load_block_entity(pos, Nbt::Compound(tag));
        let s = self.get(pos);
        if self.p.info(s).is_a("CommandBlock") {
            self.command_loaded(pos, was_auto);
        }
        if self.p.info(s).id == "minecraft:structure_block" {
            let mode = self.structure_mode(pos);
            self.set_block(pos, self.p.data.with(s, "mode", &mode.to_lowercase()), flag::CLIENTS);
        }
    }

    // The block.

    /// `StructureBlockEntity.getMode`, by its upper-case name.
    pub(crate) fn structure_mode(&self, pos: Pos) -> String {
        self.master_mode(pos, &["DATA", "SAVE", "LOAD", "CORNER"], str::to_uppercase)
    }

    /// Sets a field of the structure block's tag; one made in the world starts with its mode.
    fn set_structure_tag(&mut self, pos: Pos, key: &str, v: Nbt) {
        if self.bes.get(pos).is_some_and(|b| b.nbt.is_none()) {
            let mode = self.structure_mode(pos);
            self.set_be_tag(pos, "mode", Some(Nbt::String(mode)));
        }
        self.set_be_tag(pos, key, Some(v));
    }

    fn structure_tag(&self, pos: Pos) -> Map {
        match self.bes.get(pos).and_then(|b| b.nbt.as_ref()) {
            Some(Nbt::Compound(m)) => m.clone(),
            _ => Map::new(),
        }
    }

    /// The structure's name and corner, and its size.
    fn structure_area(&self, pos: Pos) -> (Option<String>, Pos, Pos) {
        let m = self.structure_tag(pos);
        let input = Input(&m);
        let name = input.text("name").and_then(identifier);
        let size = |k: &str| input.int_or(k, 0);
        let off = Pos::new(input.int_or("posX", 0), input.int_or("posY", 1), input.int_or("posZ", 0));
        (name, pos + off, Pos::new(size("sizeX"), size("sizeY"), size("sizeZ")))
    }

    /// `StructureBlock.trigger`.
    pub(crate) fn structure_trigger(&mut self, pos: Pos, mode: &str) {
        match mode {
            "SAVE" => _ = self.structure_save(pos, false),
            "LOAD" => self.structure_place(pos),
            "CORNER" => {
                if let (Some(id), ..) = self.structure_area(pos) {
                    self.structures.repository.remove(&id);
                }
            }
            _ => {}
        }
    }

    /// `StructureBlockEntity.saveStructure(saveToDisk)`.
    fn structure_save(&mut self, pos: Pos, to_disk: bool) -> bool {
        let (Some(id), at, size) = self.structure_area(pos) else { return false };
        let m = self.structure_tag(pos);
        let mut t = self.structure_template(&id).unwrap_or_default();
        self.fill_template(&mut t, at, size, !Input(&m).flag_or("ignoreEntities", true));
        t.author = Input(&m).text("author").unwrap_or("").to_string();
        if to_disk {
            self.structures.saved.insert(id.clone(), Template { author: "?".into(), ..t.clone() });
        }
        self.structures.repository.insert(id, t);
        true
    }

    /// The template the block names; one the simulator was not given is noted.
    fn structure_named(&mut self, pos: Pos) -> Option<Template> {
        let id = self.structure_area(pos).0?;
        let t = self.structure_template(&id);
        if t.is_none() {
            self.note(pos, format!("a structure block loads `{id}`, which this world has not saved; the game may have it"));
        }
        t
    }

    /// `StructureBlockEntity.placeStructure(level)`.
    fn structure_place(&mut self, pos: Pos) {
        if let Some(t) = self.structure_named(pos) {
            self.structure_place_template(pos, &t);
        }
    }

    /// `loadStructureInfo`.
    fn structure_load_info(&mut self, pos: Pos, t: &Template) {
        self.set_structure_tag(pos, "author", Nbt::String(t.author.clone()));
        for (k, v) in [("sizeX", t.size.x), ("sizeY", t.size.y), ("sizeZ", t.size.z)] {
            self.set_structure_tag(pos, k, Nbt::Int(v));
        }
        self.block_entity_changed(pos);
    }

    /// `StructureBlockEntity.placeStructure(level, template)`.
    fn structure_place_template(&mut self, pos: Pos, t: &Template) {
        self.structure_load_info(pos, t);
        let m = self.structure_tag(pos);
        let input = Input(&m);
        let (_, at, _) = self.structure_area(pos);
        let strict = input.flag("strict");
        let integrity = input.float_or("integrity", 1.0);
        let seed = match input.long("seed").unwrap_or(0) {
            // `createRandom`: the time of day in milliseconds for 0.
            0 => {
                if integrity < 1.0 {
                    self.chance(pos, "which blocks of a structure are left out is drawn by chance");
                }
                self.entity_seeds.next_long()
            }
            seed => seed,
        };
        let settings = Settings {
            mirror: match input.text("mirror") {
                Some("LEFT_RIGHT") => Mirror::Z,
                Some("FRONT_BACK") => Mirror::X,
                _ => Mirror::None,
            },
            rotation: match input.text("rotation") {
                Some("CLOCKWISE_90") => Rotation::Cw90,
                Some("CLOCKWISE_180") => Rotation::Cw180,
                Some("COUNTERCLOCKWISE_90") => Rotation::Ccw90,
                _ => Rotation::None,
            },
            ignore_entities: input.flag_or("ignoreEntities", true),
            known_shape: strict,
            rot: (integrity < 1.0).then(|| (integrity.clamp(0.0, 1.0), LegacyRandom::new(seed))),
        };
        let quiet = flag::SKIP_ON_PLACE | flag::SKIP_BLOCK_ENTITY_SIDEEFFECTS | flag::SUPPRESS_DROPS | flag::KNOWN_SHAPE;
        let mode = flag::CLIENTS | if strict { quiet } else { 0 };
        self.place_template(t, at, settings, LegacyRandom::new(seed), mode);
    }

    /// `PlaceCommand.placeTemplate`: whether anything was placed, or `None` for a structure the
    /// world does not have.
    pub(crate) fn place_named_template(
        &mut self,
        id: &str,
        at: Pos,
        (rotation, mirror): (Rotation, Mirror),
        (integrity, seed): (f32, i32),
        strict: bool,
    ) -> Option<bool> {
        let t = self.structure_template(id)?;
        // `createRandom`: the time of day in milliseconds for 0, taken once for each generator.
        let mut random = || LegacyRandom::new(if seed == 0 { self.entity_seeds.next_long() } else { seed as i64 });
        let rot = (integrity < 1.0).then(|| (integrity, random()));
        let random = random();
        if integrity < 1.0 && seed == 0 {
            self.chance(at, "which blocks of a structure are left out is drawn by chance");
        }
        let settings = Settings { mirror, rotation, ignore_entities: false, known_shape: strict, rot };
        let quiet = flag::SKIP_ON_PLACE | flag::SKIP_BLOCK_ENTITY_SIDEEFFECTS | flag::SUPPRESS_DROPS | flag::KNOWN_SHAPE;
        Some(self.place_template(&t, at, settings, random, flag::CLIENTS | if strict { quiet } else { 0 }))
    }

    /// What a structure block's screen does when its player closes or uses it
    /// (`ServerGamePacketListenerImpl.handleSetStructureBlock`): `data` holds the fields as the
    /// block entity saves them, those left out keeping their value, and `update` is the button
    /// pressed. `player` must be an operator in creative mode. Returns whether what was asked was
    /// done: for a structure to load, whether it was placed (a first press on one of another size
    /// only takes its size over).
    pub fn set_structure_block(&mut self, player: u64, pos: Pos, data: &Nbt, update: StructureUpdate) -> bool {
        let allowed = self.index_of(player).and_then(|i| self.player_state(i)).is_some_and(|p| p.creative && p.operator);
        let Nbt::Compound(data) = data else { return false };
        let s = self.get(pos);
        if !allowed || !self.p.info(s).is_a("StructureBlock") || self.bes.get(pos).is_none() {
            return false;
        }
        let mut m = self.structure_tag(pos);
        m.entry("mode".into()).or_insert_with(|| Nbt::String(self.structure_mode(pos)));
        m.extend(data.iter().map(|(k, v)| (k.clone(), v.clone())));
        self.load_block_entity_placed(pos, m);
        let mode = self.structure_mode(pos);
        let name = self.structure_area(pos).0;
        let done = match (name, update) {
            (None, _) => false,
            (Some(_), StructureUpdate::Data) => true,
            // `saveStructure()`, `isStructureLoadable` and `placeStructureIfSameSize`, `detectSize`.
            (Some(_), StructureUpdate::Save) => mode == "SAVE" && self.structure_save(pos, true),
            (Some(_), StructureUpdate::Load) if mode == "LOAD" => match self.structure_named(pos) {
                None => false,
                Some(t) if t.size == self.structure_area(pos).2 => {
                    self.structure_place_template(pos, &t);
                    true
                }
                Some(t) => {
                    self.structure_load_info(pos, &t);
                    false
                }
            },
            (Some(_), StructureUpdate::Scan) => mode == "SAVE" && self.structure_detect_size(pos),
            _ => false,
        };
        if self.bes.get(pos).is_some() {
            self.block_entity_changed(pos);
        }
        done
    }

    /// `StructureBlockEntity.detectSize`: the box between the corner blocks of the same name
    /// within 80 blocks, or between the only one and this block.
    fn structure_detect_size(&mut self, pos: Pos) -> bool {
        let name = self.structure_area(pos).0;
        let level = self.dimension_type();
        let ys = level.min_y..=level.max_y();
        let corners: Vec<Pos> = self
            .bes
            .map
            .keys()
            .copied()
            .filter(|p| (p.x - pos.x).abs() <= 80 && (p.z - pos.z).abs() <= 80 && ys.contains(&p.y))
            .filter(|&p| self.p.info(self.get(p)).id == "minecraft:structure_block")
            .filter(|&p| self.structure_mode(p) == "CORNER" && self.structure_area(p).0 == name)
            .collect();
        let points: Vec<Pos> = match corners.len() {
            0 => return false,
            1 => vec![corners[0], pos],
            _ => corners,
        };
        let low = |f: fn(&Pos) -> i32| points.iter().map(f).min().unwrap_or(0);
        let high = |f: fn(&Pos) -> i32| points.iter().map(f).max().unwrap_or(0);
        let min = Pos::new(low(|p| p.x), low(|p| p.y), low(|p| p.z));
        let d = Pos::new(high(|p| p.x), high(|p| p.y), high(|p| p.z)) - min;
        if d.x <= 1 || d.y <= 1 || d.z <= 1 {
            return false;
        }
        let off = min - pos;
        for (k, v) in [
            ("posX", off.x + 1),
            ("posY", off.y + 1),
            ("posZ", off.z + 1),
            ("sizeX", d.x - 1),
            ("sizeY", d.y - 1),
            ("sizeZ", d.z - 1),
        ] {
            self.set_structure_tag(pos, k, Nbt::Int(v));
        }
        self.block_entity_changed(pos);
        true
    }

    /// `StructureBlock.setPlacedBy`: the block remembers its placer's name.
    pub(crate) fn structure_placed(&mut self, pos: Pos) {
        if self.bes.get(pos).is_some()
            && let Some(name) = self.actor().and_then(|i| self.entity_plain_name(i))
        {
            self.set_structure_tag(pos, "author", Nbt::String(name));
        }
    }
}

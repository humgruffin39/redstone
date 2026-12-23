//! One way to work a world, on the real game and on the simulator.
//!
//! Positions are counted from the [`Setup::origin`] of the last [`World::reset`]; the world
//! outside what is set is empty.

use crate::ops::name_help;
use crate::{Event, FLOW_MARGIN, NOON, ORIGIN, Start, TIME_PERIOD, encode_nbt, short};
use anyhow::{Context, Result, anyhow, bail};
use rdk_core::data::{GameData, StateId};
use rdk_core::nbt::{Nbt, from_snbt, path};
use rdk_core::{Area, BlockState, Dir, Pos, StatePattern, Volume};
use rdk_real::Server;
use rdk_sim::{ChunkRules, Dimension, ErrorKind, Levels, PlayerOptions, Rules, Sim, Slot, UseResult};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The world a run starts in.
#[derive(Clone, Debug)]
pub struct Setup {
    pub dimension: Dimension,
    /// Whether the other dimensions are there too, as one server; see [`World::enter`]. The area is
    /// cleared and watched in each of them, and mobs spawn by themselves only in `dimension`.
    pub levels: bool,
    /// Whether the End ticks before the Nether. The game's code does not fix their order
    /// (`MinecraftServer.levels` is a map by identity), so it can change as the server starts again;
    /// a game that runs has the order it has.
    pub end_first: bool,
    /// What is cleared first and watched for block changes.
    pub area: Area,
    pub clock: i64,
    pub random_tick_speed: i32,
    /// Whether mobs spawn by themselves, and the biome they do it by.
    pub spawning: Option<String>,
    /// Where position `0 0 0` is in the world. The game orders some updates by where blocks are, so
    /// the same build elsewhere can run differently.
    pub origin: Pos,
    /// Whether the simulator keeps what caused each change; see [`Sim::why`].
    pub causes: bool,
    /// How chunks load and unload, where not every chunk is loaded and runs. The game's bench keeps
    /// every chunk it touches loaded, so only the simulator takes this. The forced chunks are those
    /// of `dimension`.
    pub chunks: Option<ChunkRules>,
    /// The chunks force-loaded in the other dimensions, where `chunks` is given.
    pub forced_elsewhere: Vec<(Dimension, Vec<(i32, i32)>)>,
}

impl Setup {
    /// The overworld at noon with no random ticks.
    pub fn new(min: (i32, i32, i32), max: (i32, i32, i32)) -> Setup {
        let p = |(x, y, z)| Pos::new(x, y, z);
        Setup {
            dimension: Dimension::Overworld,
            levels: false,
            end_first: false,
            area: Area::new(p(min), p(max)),
            clock: NOON,
            random_tick_speed: 0,
            spawning: None,
            origin: ORIGIN,
            causes: false,
            chunks: None,
            forced_elsewhere: Vec::new(),
        }
    }
}

/// An entity to click or hit.
#[derive(Clone, Debug)]
pub struct Target {
    pub id: String,
    pub pos: [f64; 3],
    pub health: Option<f64>,
    who: Who,
}

/// What the player that [`World::player`] put there does with what it holds.
#[derive(Clone, Copy, Debug)]
pub enum Act {
    /// Clicks the middle of a face of a block.
    Click(Pos, Dir),
    /// Uses the item in the air, the way it looks.
    Use,
    /// Starts to break a block, or says that it is broken.
    Dig(Pos),
    Undig(Pos),
    /// Opens the menu of a block, presses a button there and leaves it.
    Button(Pos, i32),
}

/// How each side knows an entity.
#[derive(Clone, Debug)]
enum Who {
    Game(String),
    Sim(u64),
}

impl Target {
    /// Its type and place in words.
    pub fn told(&self) -> String {
        format!("{} at {:.3} {:.3} {:.3}", self.id, self.pos[0], self.pos[1], self.pos[2])
    }
}

/// An entity as a world shows it.
#[derive(Clone, Debug)]
pub struct Seen {
    /// The type, without `minecraft:`.
    pub id: String,
    /// Its `CustomName`, which tells entities apart on both sides.
    pub name: String,
    pub pos: [f64; 3],
    /// `Entity.isInWall`: its eyes are in a block that suffocates it.
    pub in_wall: bool,
    /// What it saves; empty unless asked for.
    pub nbt: Nbt,
}

impl Seen {
    pub fn get(&self, keys: &[&str]) -> Option<&Nbt> {
        path(&self.nbt, keys)
    }
}

/// How the raid at a place stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RaidSeen {
    pub wave: i64,
    pub alive: i64,
    pub victory: bool,
}

enum Side<'a> {
    Game { server: &'a mut Server, base: u64 },
    Sim { sim: Box<Sim>, seed: u64, starts: VecDeque<Start>, player: Option<u64>, opener: Option<u64> },
}

/// What a pasted entity loads, and where its feet go when `0 0 0` lies at `o`.
///
/// As `StructureTemplate.placeEntities`: a copy is an entity of its own, and what hangs on a block
/// hangs where it is put.
fn pasted(e: &rdk_core::Entity, o: Pos) -> (Nbt, [f64; 3]) {
    let mut m = match &e.nbt {
        Some(Nbt::Compound(m)) => m.clone(),
        _ => HashMap::new(),
    };
    let at = abs3(e.pos, o);
    let id = if e.id.contains(':') { e.id.clone() } else { format!("minecraft:{}", e.id) };
    m.insert("id".into(), Nbt::String(id));
    m.insert("Pos".into(), Nbt::List(at.iter().map(|v| Nbt::Double(*v)).collect()));
    m.remove("UUID");
    // `TileX` and the like are `block_pos` before 1.21.5.
    let older = ["TileX", "TileY", "TileZ"].map(|k| m.remove(k).is_some()).contains(&true);
    if older || m.contains_key("block_pos") {
        let [x, y, z] = at.map(|v| v.floor() as i32);
        m.insert("block_pos".into(), Nbt::IntArray(rdk_core::nbt::IntArray::new(vec![x, y, z])));
    }
    (Nbt::Compound(m), at)
}

/// The entity ids the game gave out, for the simulator to give out too. They pick the ticks that
/// items at rest move in, and all the server makes draws them from one counter.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ids {
    /// Of what was summoned, in turn.
    pub summoned: VecDeque<u64>,
    /// Of what came out in another dimension, in turn, for each [`World::reset`].
    pub crossed: VecDeque<Vec<u64>>,
}

/// A world on one of the two sides.
pub struct World<'a> {
    side: Side<'a>,
    data: Arc<GameData>,
    origin: Pos,
    /// When each [`World::reset`] started, for the other side to start alike.
    pub starts: Vec<Start>,
    /// What the simulator could not copy, or what the game answered to commands.
    pub notes: Vec<String>,
    /// Ends a run of ticks with an error once set, from another thread.
    pub stop: Option<Arc<AtomicBool>>,
    /// What the last [`World::reset`] cleared, in the world's own positions.
    last: Option<Area>,
    /// The dimensions the last [`World::reset`] started, in the order they tick.
    dimensions: Vec<Dimension>,
    pub ids: Ids,
    /// The simulator's changes so far, those of [`World::put`] and [`World::paste`] among them.
    seen: Vec<(Dimension, Event)>,
}

/// A world to go back to, from [`World::save`].
#[derive(Clone)]
pub enum Saved {
    Sim {
        sim: Box<Sim>,
        player: Option<u64>,
        opener: Option<u64>,
        seen: Vec<(Dimension, Event)>,
    },
    /// A snapshot the bench mod keeps.
    Game(u64),
}

/// What placing a block as a player came to.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    /// The block there afterwards.
    pub state: String,
    /// What did not go as asked; empty when it did.
    pub issues: Vec<String>,
}

pub fn at(x: i32, y: i32, z: i32) -> Pos {
    Pos::new(x, y, z)
}

/// A place as a command or a tag takes it: `x y z` in a world whose origin is [`ORIGIN`].
pub fn abs(p: Pos) -> String {
    text_of(p + ORIGIN)
}

fn text_of(p: Pos) -> String {
    format!("{} {} {}", p.x, p.y, p.z)
}

fn abs3(p: [f64; 3], o: Pos) -> [f64; 3] {
    [p[0] + o.x as f64, p[1] + o.y as f64, p[2] + o.z as f64]
}

fn rel3(p: [f64; 3], o: Pos) -> [f64; 3] {
    [p[0] - o.x as f64, p[1] - o.y as f64, p[2] - o.z as f64]
}

fn list(p: Pos, o: Pos) -> Value {
    let p = p + o;
    json!([p.x, p.y, p.z])
}

fn area_list(a: Area, o: Pos) -> Value {
    json!([list(a.min, o), list(a.max, o)])
}

/// Any number in a tag.
pub fn number(v: Option<&Nbt>) -> Option<f64> {
    Some(match v? {
        Nbt::Byte(n) => *n as f64,
        Nbt::Short(n) => *n as f64,
        Nbt::Int(n) => *n as f64,
        Nbt::Long(n) => *n as f64,
        Nbt::Float(n) => *n as f64,
        Nbt::Double(n) => *n,
        _ => return None,
    })
}

pub fn text(v: Option<&Nbt>) -> Option<&str> {
    match v? {
        Nbt::String(s) => Some(s),
        _ => None,
    }
}

pub fn items(v: Option<&Nbt>) -> &[Nbt] {
    match v {
        Some(Nbt::List(l)) => l,
        _ => &[],
    }
}

/// The states of a volume's palette as `NbtUtils.readBlockState` reads them, which leaves a block its
/// default for a property value it does not know, and what was read so. A block the game does not
/// have is an error.
fn states_read(data: &GameData, v: &Volume) -> (Vec<Result<StateId>>, Vec<String>) {
    let mut said = Vec::new();
    let mut known: Vec<Result<StateId>> = v.palette.iter().map(|s| data.id_of(s)).collect();
    for (i, (s, id)) in v.palette.iter().zip(&mut known).enumerate() {
        let Err(why) = id else { continue };
        if data.block_index(&s.name).is_none() {
            continue;
        }
        let mut plain = BlockState::new(&s.name);
        for (k, value) in &s.props {
            if data.id_of(&BlockState::new(&s.name).with(k, value)).is_ok() {
                plain = plain.with(k, value);
            }
        }
        if v.blocks.contains(&(i as u32)) {
            said.push(format!("{s} is placed as {plain}: {why}"));
        }
        *id = data.id_of(&plain);
    }
    (known, said)
}

/// Writes a volume's states as the game reads them ([`World::paste`]), for commands, which refuse
/// the property values that a file may hold. Returns what was read differently.
pub fn read_states(data: &GameData, v: &mut Volume) -> Vec<String> {
    let (known, said) = states_read(data, v);
    for (s, id) in v.palette.iter_mut().zip(known) {
        if let Ok(id) = id {
            *s = data.to_state(id);
        }
    }
    said
}

impl<'a> World<'a> {
    /// The game a running bench server plays; `data` is that game's.
    pub fn game(server: &'a mut Server, data: Arc<GameData>) -> World<'a> {
        World::of(Side::Game { server, base: 0 }, data)
    }

    /// The game as the last [`World::reset`] to `setup` and what followed it left it.
    pub fn standing(server: &'a mut Server, data: Arc<GameData>, setup: &Setup) -> World<'a> {
        let o = setup.origin;
        let mut w = World::game(server, data);
        (w.origin, w.dimensions) = (o, vec![setup.dimension]);
        w.last = Some(Area::new(setup.area.min + o, setup.area.max + o));
        w
    }

    /// The simulator, drawing from `seed` and starting each [`World::reset`] when `starts` says.
    pub fn sim(data: Arc<GameData>, seed: u64, starts: Vec<Start>) -> World<'static> {
        let sim = Box::new(Sim::new(data.clone(), Rules::detect(&data)));
        World::of(Side::Sim { sim, seed, starts: starts.into(), player: None, opener: None }, data)
    }

    fn of(side: Side<'a>, data: Arc<GameData>) -> World<'a> {
        World {
            side,
            data,
            origin: ORIGIN,
            starts: Vec::new(),
            notes: Vec::new(),
            stop: None,
            last: None,
            dimensions: Vec::new(),
            ids: Ids::default(),
            seen: Vec::new(),
        }
    }

    /// Whether this is the simulator.
    pub fn is_sim(&self) -> bool {
        matches!(self.side, Side::Sim { .. })
    }

    /// Clears the world and starts it as `setup` says.
    pub fn reset(&mut self, setup: &Setup) -> Result<()> {
        self.keep_notes();
        let o = setup.origin;
        self.origin = o;
        let data = &self.data;
        let start = match &mut self.side {
            Side::Game { server, base } => {
                if setup.chunks.is_some() {
                    bail!("the game's bench keeps every chunk loaded");
                }
                server.call("player", json!({}))?;
                let notes = &mut self.notes;
                for rule in ["spawn_mobs", "spawn_monsters"] {
                    say(server, notes, &format!("gamerule {rule} false"))?;
                }
                // What the scenario before left, in the dimension it was in.
                let m = Pos::new(FLOW_MARGIN, 0, FLOW_MARGIN);
                for d in &self.dimensions {
                    let Some(a) =
                        self.last.and_then(|a| if self.dimensions.len() > 1 { within_height(a, *d) } else { Some(a) })
                    else {
                        continue;
                    };
                    server.call("dimension", json!({ "dimension": d.id() }))?;
                    // Whatever flew or fell out of it goes too.
                    let far = Pos::new(64, 256, 64);
                    server
                        .call("remove", json!({ "area": area_list(Area::new(a.min - far, a.max + far), Pos::ZERO) }))?;
                    clear_all(server, Area::new(a.min - m, a.max + m), Pos::ZERO)?;
                }
                let there = dimensions_of(&server.call("hello", Value::Null)?)?;
                let end_first = there.ends_with(&[Dimension::TheEnd, Dimension::TheNether]);
                if setup.end_first && !end_first {
                    bail!("this server ticks the Nether before the End, and keeps to it until it starts again");
                }
                self.dimensions = if setup.levels { there } else { vec![setup.dimension] };
                for d in &self.dimensions {
                    let area = Area::new(setup.area.min + o, setup.area.max + o);
                    let Some(area) = (if setup.levels { within_height(area, *d) } else { Some(area) }) else {
                        continue;
                    };
                    server.call("dimension", json!({ "dimension": d.id() }))?;
                    let all = Area::new(area.min - m, area.max + m);
                    clear_all(server, all, Pos::ZERO)?;
                    if *d == Dimension::TheNether {
                        wall_off(server, notes, all, Pos::ZERO)?;
                    }
                }
                server.call("dimension", json!({ "dimension": setup.dimension.id() }))?;
                if let Some(biome) = &setup.spawning {
                    say(server, notes, MANY_BLOCKS)?;
                    let (a, b) = (text_of(setup.area.min + o), text_of(setup.area.max + o));
                    say(server, notes, &format!("fillbiome {a} {b} minecraft:{biome}"))?;
                    // Nothing spawns near the world's spawn point, which the simulator does not know.
                    say(server, notes, "setworldspawn 100000 100 100000")?;
                }
                let now = server.call("hello", Value::Null)?["game_time"].as_u64().context("no game time in hello")?;
                server.call("tick", json!({ "n": now.next_multiple_of(TIME_PERIOD) - now }))?;
                server.call("start", json!({ "clock": setup.clock, "random_tick_speed": setup.random_tick_speed }))?;
                for (i, d) in self.dimensions.iter().enumerate() {
                    server.call("dimension", json!({ "dimension": d.id() }))?;
                    server.call("watch", json!({ "areas": [area_list(setup.area, o)], "others": i > 0 }))?;
                }
                server.call("dimension", json!({ "dimension": setup.dimension.id() }))?;
                let hello = server.call("hello", Value::Null)?;
                *base = hello["tick"].as_u64().context("no tick in hello")?;
                self.ids.crossed.push_back(Vec::new());
                let end_first = setup.levels && end_first;
                Start { game_time: now.next_multiple_of(TIME_PERIOD), clock: setup.clock, end_first }
            }
            Side::Sim { sim, seed, starts, player, opener } => {
                let mut rules = Rules::detect(data);
                rules.set_dimension(data, setup.dimension);
                rules.random_tick_speed = setup.random_tick_speed;
                rules.chunks = setup.chunks.clone();
                let plain = rules.clone();
                if let Some(biome) = &setup.spawning {
                    rules.natural_spawning = true;
                    if !rules.set_biome(data, biome) {
                        bail!("the game data has no biome {biome}");
                    }
                }
                let start = starts.pop_front().unwrap_or(Start {
                    game_time: TIME_PERIOD,
                    clock: setup.clock,
                    end_first: setup.end_first,
                });
                // Another seed each time, so that repeated fixtures draw anew.
                let seed = *seed + 1000 * self.starts.len() as u64;
                **sim = if setup.levels {
                    let all = [Dimension::Overworld, Dimension::TheNether, Dimension::TheEnd].map(|d| {
                        let mut r = if d == setup.dimension { rules.clone() } else { plain.clone() };
                        if d != setup.dimension {
                            r.set_dimension(data, d);
                            let forced = setup.forced_elsewhere.iter().filter(|(e, _)| *e == d);
                            let forced: Vec<_> = forced.flat_map(|(_, c)| c).copied().collect();
                            r.chunks.iter_mut().for_each(|c| c.forced = forced.clone());
                        }
                        if d != Dimension::Overworld {
                            r.respawn_point = None;
                        }
                        r
                    });
                    let mut levels = Levels::with_rules(data.clone(), all);
                    levels.seed(seed);
                    if start.end_first {
                        levels.set_order(Dimension::TheEnd);
                    }
                    levels.into_level(setup.dimension)
                } else {
                    let mut sim = Sim::new(data.clone(), rules);
                    sim.seed(seed);
                    sim
                };
                sim.start_at(start.game_time, start.clock);
                sim.crossing_ids(self.ids.crossed.pop_front().unwrap_or_default());
                sim.load_chunks();
                sim.trace_causes(setup.causes);
                self.dimensions = sim.all_levels();
                for d in sim.all_levels() {
                    sim.enter_level(d);
                    sim.watch(vec![Area::new(setup.area.min + o, setup.area.max + o)]);
                }
                sim.enter_level(setup.dimension);
                (*player, *opener) = (None, None);
                start
            }
        };
        self.last = Some(Area::new(setup.area.min + o, setup.area.max + o));
        self.seen.clear();
        self.starts.push(start);
        for rule in ["spawn_mobs", "spawn_monsters"] {
            self.command(&format!("gamerule {rule} {}", setup.spawning.is_some()))?;
        }
        Ok(())
    }

    /// Goes to another dimension of a world made with [`Setup::levels`]: what is done and asked
    /// from then on is there. All of them go on ticking together.
    pub fn enter(&mut self, d: Dimension) -> Result<()> {
        if !self.dimensions.contains(&d) {
            let has: Vec<&str> = self.dimensions.iter().map(|d| d.id()).collect();
            bail!("this world has only {}: it was made without the other dimensions", has.join(", "));
        }
        if matches!(self.side, Side::Sim { opener: Some(_), .. }) {
            bail!("close the container that is open first");
        }
        self.go(d)
    }

    /// [`World::enter`] for looking alone.
    pub(crate) fn go(&mut self, d: Dimension) -> Result<()> {
        match &mut self.side {
            Side::Game { server, .. } => {
                server.call("dimension", json!({ "dimension": d.id() }))?;
            }
            Side::Sim { sim, .. } => {
                sim.enter_level(d);
            }
        }
        Ok(())
    }

    /// The dimensions there are, in the order they tick: the one of the [`Setup`], or all three.
    pub fn dimensions(&self) -> &[Dimension] {
        &self.dimensions
    }

    fn keep_notes(&mut self) {
        if let Side::Sim { sim, .. } = &mut self.side {
            let home = sim.dimension();
            for d in sim.all_levels() {
                sim.enter_level(d);
                for n in sim.take_notes() {
                    let note = format!("{}: {}", n.block, n.what);
                    if !self.notes.contains(&note) {
                        self.notes.push(note);
                    }
                }
            }
            sim.enter_level(home);
        }
    }

    /// The notes so far.
    pub fn take_notes(&mut self) -> Vec<String> {
        self.keep_notes();
        std::mem::take(&mut self.notes)
    }

    /// The game time now.
    pub fn time(&mut self) -> Result<u64> {
        match &mut self.side {
            Side::Game { server, .. } => {
                server.call("hello", Value::Null)?["game_time"].as_u64().context("no game time in hello")
            }
            Side::Sim { sim, .. } => Ok(sim.game_time()),
        }
    }

    /// Writes blocks as a paste does, with no updates: each a position, a state and, where not
    /// empty, its block entity's tag as text.
    pub fn put(&mut self, blocks: &[(Pos, &str, &str)]) -> Result<()> {
        let o = self.origin;
        match &mut self.side {
            Side::Game { server, .. } => {
                let mut out = Vec::new();
                for (p, state, tag) in blocks {
                    let q = *p + o;
                    out.push(match *tag {
                        "" => json!([q.x, q.y, q.z, state]),
                        tag => json!([q.x, q.y, q.z, state, encode_nbt(&from_snbt(tag)?)?]),
                    });
                }
                server.call("set", json!({ "blocks": out, "update": false }))?;
            }
            Side::Sim { sim, .. } => {
                for (p, state, tag) in blocks {
                    let id = sim.data().id_of(&BlockState::parse(state)?)?;
                    put_seen(sim, &mut self.seen, self.last, *p + o, id, o);
                    if !tag.is_empty() {
                        sim.load_block_entity_in_level(*p + o, from_snbt(tag)?);
                        sim.block_entity_changed(*p + o);
                    }
                }
            }
        }
        Ok(())
    }

    /// Fills a box with one block, with no updates.
    pub fn fill(&mut self, a: Pos, b: Pos, state: &str) -> Result<()> {
        let area = Area::new(a, b);
        let mut blocks = Vec::with_capacity(area.volume());
        for y in area.min.y..=area.max.y {
            for z in area.min.z..=area.max.z {
                blocks.extend((area.min.x..=area.max.x).map(|x| (at(x, y, z), state, "")));
            }
        }
        self.put(&blocks)
    }

    /// Sets a block with all of its updates.
    pub fn set(&mut self, p: Pos, state: &str) -> Result<()> {
        let o = self.origin;
        match &mut self.side {
            Side::Game { server, .. } => {
                let q = p + o;
                server.call("set", json!({ "blocks": [[q.x, q.y, q.z, state]], "update": true }))?;
            }
            Side::Sim { sim, .. } => {
                let id = sim.data().id_of(&BlockState::parse(state)?)?;
                sim.set(p + o, id);
            }
        }
        Ok(())
    }

    /// The block at `p`, without `minecraft:`.
    pub fn block(&mut self, p: Pos) -> Result<String> {
        let o = self.origin;
        Ok(match &mut self.side {
            Side::Game { server, .. } => {
                let got =
                    server.call("get", json!({ "area": area_list(Area::point(p), o), "block_entities": false }))?;
                short(got["palette"][0].as_str().context("no block in get")?)
            }
            Side::Sim { sim, .. } => short(sim.data().name(sim.peek(p + o))),
        })
    }

    /// What the block entity at `p` saves.
    pub fn block_tag(&mut self, p: Pos) -> Result<Option<Nbt>> {
        let o = self.origin;
        Ok(match &mut self.side {
            Side::Game { server, .. } => {
                let got = server.call("get", json!({ "area": area_list(Area::point(p), o) }))?;
                got["block_entities"][0][3].as_str().map(crate::decode_nbt).transpose()?
            }
            Side::Sim { sim, .. } => sim.block_entity_data(p + o),
        })
    }

    /// Clicks the middle of a face of a block with an empty hand, looking straight at it.
    pub fn use_block(&mut self, p: Pos, face: Dir) -> Result<()> {
        let o = self.origin;
        match &mut self.side {
            Side::Game { server, .. } => {
                server.call("use", json!({ "pos": list(p, o), "face": face, "look": face.opposite() }))?;
            }
            Side::Sim { sim, .. } => {
                let (q, f) = (p + o, Pos::new(0, 0, 0).offset(face));
                let on = |c: i32, d: i32| c as f64 + 0.5 + d as f64 * 0.5;
                let facing = if face.is_horizontal() { face.opposite() } else { Dir::South };
                let hit = [on(q.x, f.x), on(q.y, f.y), on(q.z, f.z)];
                acting(sim, q, "clicks", |s| s.use_block_on(q, face, hit, facing));
            }
        }
        Ok(())
    }

    /// Opens or closes the lid of the container at `p`, as a player at its menu does.
    pub fn open(&mut self, p: Pos, open: bool) -> Result<()> {
        let o = self.origin;
        match &mut self.side {
            Side::Game { server, .. } => {
                server.call("open", json!({ "pos": list(p, o), "open": open }))?;
            }
            Side::Sim { sim, opener, .. } => {
                if open {
                    // Beside the box and in reach of it, in nobody's way.
                    let near = abs3([p.x as f64 + 0.5, p.y as f64, p.z as f64 + 3.5], o);
                    let flying = PlayerOptions { creative: true, flying: true, ..Default::default() };
                    let who = sim.add_player(near, &flying);
                    if !acting(sim, p + o, "opens the container", |s| s.player_open_container(who, p + o)) {
                        bail!("the simulator's player cannot open the container at {p:?}");
                    }
                    *opener = Some(who);
                } else if let Some(who) = opener.take() {
                    acting(sim, p + o, "closes the container", |s| s.player_close_container(who));
                }
            }
        }
        Ok(())
    }

    /// Loads an entity with its feet at `pos` from its tag as text.
    pub fn summon(&mut self, id: &str, pos: [f64; 3], tag: &str) -> Result<()> {
        let o = self.origin;
        match &mut self.side {
            Side::Game { server, .. } => {
                let made = server.call("summon", json!({ "entity": id, "pos": abs3(pos, o), "snbt": tag }))?;
                self.ids.summoned.push_back(made["eid"].as_u64().context("no eid in summon")?);
            }
            Side::Sim { sim, .. } => {
                let Nbt::Compound(mut m) = from_snbt(tag)? else { bail!("not a compound: {tag}") };
                m.insert("id".into(), Nbt::String(format!("minecraft:{id}")));
                if let Some(eid) = self.ids.summoned.pop_front() {
                    sim.next_entity_id(eid);
                }
                sim.load_entity(&Nbt::Compound(m), Some(abs3(pos, o))).ok_or_else(|| anyhow!("cannot make {id}"))?;
            }
        }
        Ok(())
    }

    /// Puts the one player there is at `pos`, in creative or survival mode; it stays still.
    pub fn player(&mut self, pos: [f64; 3], creative: bool) -> Result<()> {
        let o = self.origin;
        match &mut self.side {
            Side::Game { server, .. } => {
                let mode = if creative { "creative" } else { "survival" };
                server.call("player", json!({ "pos": abs3(pos, o), "mode": mode }))?;
            }
            Side::Sim { sim, player, .. } => {
                if let Some(who) = player.take() {
                    let home = sim.dimension();
                    for d in sim.all_levels() {
                        sim.enter_level(d);
                        sim.entities_mut_for_tests().iter_mut().filter(|e| e.uid == who).for_each(|e| e.alive = false);
                    }
                    sim.enter_level(home);
                }
                let who = sim.add_player(abs3(pos, o), &PlayerOptions { creative, ..Default::default() });
                // The game's one takes no damage either, as nobody is there to bring it back.
                if let Some(l) = living(sim, who) {
                    l.invulnerable = true;
                }
                *player = Some(who);
            }
        }
        Ok(())
    }

    /// Has the player there do something. Returns whether that came to anything: the click or use was
    /// taken, the block is gone or the menu knew the button. It holds what a command gave it.
    pub fn act(&mut self, act: Act) -> Result<bool> {
        let o = self.origin;
        match &mut self.side {
            Side::Game { server, .. } => {
                let args = match act {
                    Act::Click(p, face) => json!({ "act": "click", "pos": list(p, o), "face": face }),
                    Act::Use => json!({ "act": "use" }),
                    Act::Dig(p) => json!({ "act": "dig", "pos": list(p, o) }),
                    Act::Undig(p) => json!({ "act": "undig", "pos": list(p, o) }),
                    Act::Button(p, b) => json!({ "act": "button", "pos": list(p, o), "button": b }),
                };
                Ok(server.call("act", args)? == true)
            }
            Side::Sim { sim, player, .. } => {
                let who = player.context("no player is in the level")?;
                let took = |r: UseResult| !matches!(r, UseResult::Pass | UseResult::Fail);
                Ok(match act {
                    Act::Click(p, face) => {
                        let (q, f) = (p + o, Pos::ZERO.offset(face));
                        let on = |c: i32, d: i32| c as f64 + 0.5 + d as f64 * 0.5;
                        let hit = [on(q.x, f.x), on(q.y, f.y), on(q.z, f.z)];
                        took(acting(sim, q, "clicks", |s| s.player_use_item_on(who, Slot::MainHand, q, face, hit)))
                    }
                    Act::Use => took(sim.player_use_item(who, Slot::MainHand)),
                    Act::Dig(p) => {
                        acting(sim, p + o, "breaks the block", |s| s.player_start_digging(who, p + o));
                        sim.data().name(sim.peek(p + o)).ends_with("air")
                    }
                    Act::Undig(p) => {
                        acting(sim, p + o, "breaks the block", |s| s.player_stop_digging(who, p + o));
                        sim.data().name(sim.peek(p + o)).ends_with("air")
                    }
                    Act::Button(p, b) => {
                        let done = sim.player_open_container(who, p + o) && sim.player_menu_button(who, b);
                        sim.player_close_container(who);
                        done
                    }
                })
            }
        }
    }

    /// Runs a command, which must hold no relative place.
    pub fn command(&mut self, cmd: &str) -> Result<()> {
        let o = self.origin;
        match &mut self.side {
            Side::Game { server, .. } => {
                say(server, &mut self.notes, cmd)?;
                self.note_crossed()?;
            }
            Side::Sim { sim, .. } => {
                let errors = sim.run_command(o, cmd);
                if let Some(e) = errors.iter().find(|e| !matches!(e.kind, ErrorKind::Failed)) {
                    bail!("`{cmd}`: {}", e.message);
                }
            }
        }
        Ok(())
    }

    /// Adds a function, named `namespace:path`.
    pub fn function(&mut self, name: &str, lines: &[&str]) -> Result<()> {
        match &mut self.side {
            Side::Game { server, .. } => {
                server.call("function", json!({ "name": name, "lines": lines }))?;
            }
            Side::Sim { sim, .. } => sim.add_function(name, &lines.join("\n")).map_err(|e| anyhow!("{name}: {e}"))?,
        }
        Ok(())
    }

    /// Marks an area as a piece of a generated structure, for what spawns there.
    pub fn structure(&mut self, id: &str, area: Area) -> Result<()> {
        let o = self.origin;
        match &mut self.side {
            Side::Game { server, .. } => {
                server.call("structure", json!({ "structure": id, "area": area_list(area, o) }))?;
            }
            Side::Sim { sim, .. } => {
                sim.add_generated_structure(id, vec![Area::new(area.min + o, area.max + o)]);
            }
        }
        Ok(())
    }

    /// Starts a raid at `p` as a raid omen of `level` does.
    pub fn start_raid(&mut self, p: Pos, level: i32) -> Result<()> {
        let o = self.origin;
        match &mut self.side {
            Side::Game { server, .. } => {
                server.call("raid", json!({ "pos": list(p, o), "omen": level }))?;
            }
            Side::Sim { sim, .. } => {
                // A player for the omen alone, who is gone before anything ticks.
                let who = sim.add_player(abs3([p.x as f64, p.y as f64, p.z as f64], o), &PlayerOptions::default());
                sim.start_raid(who, p + o, level);
                sim.entities_mut_for_tests().iter_mut().filter(|e| e.uid == who).for_each(|e| e.alive = false);
            }
        }
        Ok(())
    }

    /// The raid at `p`, if one is going on or has just ended.
    pub fn raid(&mut self, p: Pos) -> Result<Option<RaidSeen>> {
        let o = self.origin;
        Ok(match &mut self.side {
            Side::Game { server, .. } => {
                let r = server.call("raid", json!({ "pos": list(p, o) }))?;
                let num = |k: &str| r[k].as_i64().with_context(|| format!("no {k} in {r}"));
                if r.is_null() {
                    None
                } else {
                    Some(RaidSeen { wave: num("wave")?, alive: num("alive")?, victory: r["victory"] == true })
                }
            }
            Side::Sim { sim, .. } => sim.raid_at(p + o).map(|r| RaidSeen {
                wave: r.groups_spawned as i64,
                alive: r.raiders_alive() as i64,
                victory: r.is_victory(),
            }),
        })
    }

    /// Fails once [`World::stop`] is set.
    pub fn go_on(&self) -> Result<()> {
        stopped(&self.stop)
    }

    /// Lets the game run.
    pub fn tick(&mut self, n: u32) -> Result<()> {
        match &mut self.side {
            Side::Game { server, .. } => {
                let mut left = n;
                while left > 0 {
                    let now = left.min(if self.stop.is_some() { 200 } else { left });
                    server.call("tick", json!({ "n": now }))?;
                    left -= now;
                    stopped(&self.stop)?;
                }
                self.note_crossed()?;
            }
            Side::Sim { sim, .. } => {
                for _ in 0..n {
                    sim.tick();
                    stopped(&self.stop)?;
                }
            }
        }
        Ok(())
    }

    /// Keeps the ids of what came out in another dimension of the game since this was last asked.
    fn note_crossed(&mut self) -> Result<()> {
        if let (Side::Game { server, .. }, true) = (&mut self.side, self.dimensions.len() > 1) {
            let crossed = server.call("crossed", Value::Null)?;
            let crossed = crossed.as_array().context("no list of what crossed")?;
            if let Some(ids) = self.ids.crossed.back_mut() {
                ids.extend(crossed.iter().filter_map(Value::as_u64));
            }
        }
        Ok(())
    }

    /// Lets the game run `n` ticks and looks at the entities in `area` after every `every`th.
    /// With `full`, what they save is there too.
    pub fn sample(&mut self, n: u32, every: u32, area: Area, full: bool) -> Result<Vec<Vec<Seen>>> {
        let o = self.origin;
        match &mut self.side {
            Side::Game { server, .. } => {
                let sample = json!({ "area": area_list(area, o), "every": every, "nbt": full });
                let r = server.call("tick", json!({ "n": n, "sample": sample }))?;
                self.note_crossed()?;
                r["samples"].as_array().context("no samples")?.iter().map(|s| seen_in_game(s, o)).collect()
            }
            Side::Sim { sim, .. } => {
                let mut out = Vec::new();
                for t in 1..=n {
                    sim.run(1);
                    if t % every == 0 {
                        out.push(seen_in_sim(sim, area, o, full));
                    }
                }
                Ok(out)
            }
        }
    }

    /// The entities in an area now, players left out, with what they save.
    pub fn entities(&mut self, area: Area) -> Result<Vec<Seen>> {
        let o = self.origin;
        match &mut self.side {
            Side::Game { server, .. } => {
                seen_in_game(&server.call("entities", json!({ "area": area_list(area, o), "nbt": true }))?, o)
            }
            Side::Sim { sim, .. } => Ok(seen_in_sim(sim, area, o, true)),
        }
    }

    /// Takes every entity but players out of an area, with nothing dropped.
    pub fn remove_entities(&mut self, area: Area) -> Result<()> {
        let o = self.origin;
        match &mut self.side {
            Side::Game { server, .. } => {
                server.call("remove", json!({ "area": area_list(area, o) }))?;
            }
            Side::Sim { sim, .. } => {
                for e in sim.entities_mut_for_tests() {
                    if touches(e, area, o) && !is_player(e) {
                        e.alive = false;
                    }
                }
            }
        }
        Ok(())
    }

    /// The block changes since the last call or the start, counted from the origin and the start.
    pub fn changes(&mut self) -> Result<Vec<Event>> {
        let o = self.origin;
        match &mut self.side {
            Side::Game { server, base } => {
                let trace = server.call("trace", Value::Null)?;
                crate::events_of(&trace, *base, o)
            }
            Side::Sim { sim, .. } => {
                let changes = sim.take_changes();
                let here = sim.dimension();
                let (now, later) = std::mem::take(&mut self.seen).into_iter().partition(|(d, _)| *d == here);
                self.seen = later;
                let now: Vec<(Dimension, Event)> = now;
                let mut all: Vec<Event> = now.into_iter().map(|(_, e)| e).collect();
                all.extend(changes.iter().map(|c| crate::event_of(sim.data(), c, o)));
                Ok(all)
            }
        }
    }

    /// The game's block and item data.
    pub fn data(&self) -> &Arc<GameData> {
        &self.data
    }

    /// Where position `0 0 0` is in the world.
    pub fn origin(&self) -> Pos {
        self.origin
    }

    /// The simulator behind this world, for what only it can tell: causes, signals, scheduled
    /// ticks. Its positions are the world's own, [`World::origin`] further than this world's.
    pub fn simulator(&self) -> Option<&Sim> {
        match &self.side {
            Side::Sim { sim, .. } => Some(sim),
            Side::Game { .. } => None,
        }
    }

    pub fn simulator_mut(&mut self) -> Option<&mut Sim> {
        match &mut self.side {
            Side::Sim { sim, .. } => Some(sim),
            Side::Game { .. } => None,
        }
    }

    /// The bench server behind this world, for the modules here that ask it for more.
    pub(crate) fn server_mut(&mut self) -> Option<&mut Server> {
        match &mut self.side {
            Side::Game { server, .. } => Some(server),
            Side::Sim { .. } => None,
        }
    }

    /// A second world that goes on from where this one is; the game has only one world.
    pub fn fork(&self) -> Option<World<'static>> {
        let Side::Sim { sim, seed, starts, player, opener } = &self.side else { return None };
        let side =
            Side::Sim { sim: sim.clone(), seed: *seed, starts: starts.clone(), player: *player, opener: *opener };
        Some(World {
            side,
            data: self.data.clone(),
            origin: self.origin,
            starts: self.starts.clone(),
            notes: self.notes.clone(),
            stop: self.stop.clone(),
            last: self.last,
            dimensions: self.dimensions.clone(),
            ids: self.ids.clone(),
            seen: self.seen.clone(),
        })
    }

    /// Keeps the world as it is now. The simulator keeps everything. The game keeps the area of the
    /// last [`World::reset`] with its entities and pending ticks, but neither its random numbers nor
    /// its time.
    pub fn save(&mut self) -> Result<Saved> {
        Ok(match &mut self.side {
            Side::Game { server, .. } => {
                let area = self.last.context("reset the world before saving it")?;
                if self.dimensions.len() > 1 {
                    bail!("the bench of the real game saves one dimension, and this world has them all");
                }
                let r = server.call("snapshot", json!({ "area": area_list(area, Pos::ZERO) }))?;
                Saved::Game(r["snapshot"].as_u64().context("the snapshot has no number")?)
            }
            Side::Sim { sim, player, opener, .. } => {
                Saved::Sim { sim: sim.clone(), player: *player, opener: *opener, seen: self.seen.clone() }
            }
        })
    }

    /// Puts the world back as [`World::save`] kept it.
    pub fn restore(&mut self, saved: &Saved) -> Result<()> {
        match (&mut self.side, saved) {
            (Side::Game { server, .. }, Saved::Game(id)) => {
                server.call("restore", json!({ "snapshot": id }))?;
            }
            (Side::Sim { sim, player, opener, .. }, Saved::Sim { sim: s, player: p, opener: o, seen }) => {
                self.seen = seen.clone();
                *sim = s.clone();
                (*player, *opener) = (*p, *o);
            }
            _ => bail!("that save is from the other side"),
        }
        Ok(())
    }

    /// Writes the blocks, block entities and entities of a volume with no updates, as a paste does;
    /// its air is left out. Returns what could not be made, and which property values this game does
    /// not know; a block keeps its default for those, as in `NbtUtils.readBlockState`.
    pub fn paste(&mut self, v: &Volume) -> Result<Vec<String>> {
        let o = self.origin;
        let (known, mut failed) = states_read(&self.data, v);
        let mut missing: Vec<String> = Vec::new();
        for (i, (s, id)) in v.palette.iter().zip(&known).enumerate() {
            if let Err(e) = id
                && v.blocks.contains(&(i as u32))
            {
                missing.push(format!("{s}: {e}"));
            }
        }
        if !missing.is_empty() {
            missing.truncate(10);
            bail!(
                "this game does not know some of the blocks, as in a file from another version: {}",
                missing.join("; ")
            );
        }
        let solid = v.area.iter().zip(&v.blocks).filter(|(_, i)| !v.palette[**i as usize].is_air());
        match &mut self.side {
            Side::Game { server, .. } => {
                let name =
                    |id: &Result<StateId>| id.as_ref().map(|id| self.data.to_state(*id).full()).unwrap_or_default();
                let names: Vec<String> = known.iter().map(name).collect();
                let mut out = Vec::new();
                for (p, i) in solid {
                    let (q, name) = (p + o, &names[*i as usize]);
                    out.push(match v.block_entities.get(&p) {
                        Some(tag) => json!([q.x, q.y, q.z, name, encode_nbt(tag)?]),
                        None => json!([q.x, q.y, q.z, name]),
                    });
                    if out.len() == 20_000 {
                        server.call("set", json!({ "blocks": std::mem::take(&mut out), "update": false }))?;
                    }
                }
                server.call("set", json!({ "blocks": out, "update": false }))?;
            }
            Side::Sim { sim, .. } => {
                let (low, high) = (sim.min_y(), sim.max_y());
                for (p, i) in solid.filter(|(p, _)| (low..=high).contains(&(p.y + o.y))) {
                    if let Ok(id) = known[*i as usize] {
                        put_seen(sim, &mut self.seen, self.last, p + o, id, o);
                    }
                    if let Some(tag) = v.block_entities.get(&p) {
                        sim.load_block_entity_in_level(p + o, tag.clone());
                        sim.block_entity_changed(p + o);
                    }
                }
            }
        }
        if let Side::Sim { sim, .. } = &self.side {
            let (low, high) = (sim.min_y(), sim.max_y());
            let solid = v.solid().filter(|(p, _)| !(low..=high).contains(&(p.y + o.y))).count();
            if solid > 0 {
                failed.push(format!("{solid} blocks outside the build height, {low} to {high}"));
            }
        }
        for e in &v.entities {
            let (tag, at) = pasted(e, o);
            let made = match &mut self.side {
                Side::Game { server, .. } => server
                    .call("summon", json!({ "entity": e.id, "pos": at, "nbt": encode_nbt(&tag)? }))
                    .map_err(|e| e.to_string()),
                Side::Sim { sim, .. } => sim
                    .load_entity(&tag, Some(at))
                    .map(|_| Value::Null)
                    .ok_or_else(|| "the simulator cannot make it".to_string()),
            };
            if let Err(why) = made {
                failed.push(format!("{} at {:.1} {:.1} {:.1}: {why}", e.id, e.pos[0], e.pos[1], e.pos[2]));
            }
        }
        Ok(failed)
    }

    /// The blocks, block entities and entities of an area.
    pub fn volume(&mut self, area: Area) -> Result<Volume> {
        let o = self.origin;
        let mut palette = vec![BlockState::air()];
        let mut blocks = Vec::with_capacity(area.volume());
        let mut tags = Vec::new();
        match &mut self.side {
            Side::Game { server, .. } => {
                let mut ids: HashMap<String, u32> = HashMap::new();
                // A slab at a time, as a reply is one line of text.
                for y in area.min.y..=area.max.y {
                    let slab = Area::new(at(area.min.x, y, area.min.z), at(area.max.x, y, area.max.z));
                    let got = server.call("get", json!({ "area": area_list(slab, o) }))?;
                    let mut here = Vec::new();
                    for name in got["palette"].as_array().context("no palette in get")? {
                        let name = name.as_str().context("a palette entry is no text")?;
                        here.push(match ids.get(name) {
                            Some(id) => *id,
                            None => {
                                palette.push(BlockState::parse(name)?);
                                ids.insert(name.to_string(), palette.len() as u32 - 1);
                                palette.len() as u32 - 1
                            }
                        });
                    }
                    for i in got["data"].as_array().context("no data in get")? {
                        let i = i.as_u64().context("a block is no number")? as usize;
                        blocks.push(*here.get(i).context("a block is outside the palette")?);
                    }
                    for b in got["block_entities"].as_array().context("no block entities in get")? {
                        let c = |i: usize| b[i].as_i64().map(|v| v as i32).context("a block entity has no place");
                        let tag = crate::decode_nbt(b[3].as_str().context("a block entity has no tag")?)?;
                        tags.push((Pos::new(c(0)?, c(1)?, c(2)?) - o, tag));
                    }
                }
            }
            Side::Sim { sim, .. } => {
                let mut ids: HashMap<StateId, u32> = HashMap::new();
                for p in area.iter() {
                    let s = sim.peek(p + o);
                    blocks.push(*ids.entry(s).or_insert_with(|| {
                        palette.push(sim.data().to_state(s));
                        palette.len() as u32 - 1
                    }));
                    if let Some(tag) = sim.block_entity_data(p + o) {
                        tags.push((p, tag));
                    }
                }
            }
        }
        let mut v = Volume::from_parts(area, palette, blocks);
        v.block_entities = tags.into_iter().collect();
        v.entities = self
            .entities(area)?
            .into_iter()
            .map(|e| rdk_core::Entity { id: e.id, pos: e.pos, uuid: None, nbt: Some(e.nbt) })
            .collect();
        Ok(v)
    }

    /// Places a block as a player does, choosing where to click so it comes out as `state`, then
    /// clicking it until its other properties match.
    pub fn place(&mut self, p: Pos, state: &str) -> Result<Placed> {
        let want = StatePattern::parse(state)?;
        name_help(&self.data, &want.0)?;
        let o = self.origin;
        match &mut self.side {
            Side::Game { server, .. } => {
                match server.call("place", json!({ "pos": list(p, o), "state": want.0.full() })) {
                    Ok(r) => {
                        let list = r["issues"].as_array().map(Vec::as_slice).unwrap_or_default();
                        Ok(Placed {
                            state: short(r["state"].as_str().unwrap_or_default()),
                            issues: list.iter().filter_map(|v| v.as_str()).map(|s| s.replace('_', " ")).collect(),
                        })
                    }
                    // The game refuses to place into an occupied block.
                    Err(e) if server.alive() => Ok(Placed { state: self.block(p)?, issues: vec![e.to_string()] }),
                    Err(e) => Err(e),
                }
            }
            Side::Sim { sim, .. } => {
                let placed = acting(sim, p + o, "places a block", |s| s.place_like_player(p + o, &want));
                let now = sim.data().to_state(sim.peek(p + o));
                let issues = match placed {
                    None => vec!["cannot place it here: the place is taken or nothing holds it".to_string()],
                    Some(_) if now.name != want.0.name => vec!["did not stay".to_string()],
                    Some(_) if !want.matches(&now) => vec!["state differs".to_string()],
                    Some(_) => Vec::new(),
                };
                Ok(Placed { state: now.to_string(), issues })
            }
        }
    }

    /// Clicks the middle of a face of a block with a stack of `item` in hand. Returns whether the
    /// click was used.
    pub fn use_item(&mut self, p: Pos, face: Dir, item: &str) -> Result<bool> {
        self.use_with(p, face, Some(item), false)
    }

    /// Clicks the middle of a face of a block with a stack of `item` or an empty hand, sneaking or
    /// not. Returns whether the click was used.
    pub fn use_with(&mut self, p: Pos, face: Dir, item: Option<&str>, sneak: bool) -> Result<bool> {
        let o = self.origin;
        match &mut self.side {
            Side::Game { server, .. } => {
                let args =
                    json!({ "pos": list(p, o), "face": face, "look": face.opposite(), "item": item, "sneak": sneak });
                let r = server.call("use", args)?;
                Ok(r["result"].as_str().is_some_and(|r| r != "pass" && r != "fail"))
            }
            Side::Sim { sim, .. } => {
                let (q, f) = (p + o, Pos::ZERO.offset(face));
                let on = |c: i32, d: i32| c as f64 + 0.5 + d as f64 * 0.5;
                let hit = [on(q.x, f.x), on(q.y, f.y), on(q.z, f.z)];
                let facing = if face.is_horizontal() { face.opposite() } else { Dir::South };
                let held = item.map(|i| sim.held(i));
                if !sneak {
                    return Ok(acting(sim, q, "clicks", |sim| match held {
                        Some(held) => sim.use_item_on(q, &held, face, hit, facing),
                        None => sim.use_block_on(q, face, hit, facing),
                    }));
                }
                // As far off as the game's bench player stands.
                let yaw = [Dir::South, Dir::West, Dir::North, Dir::East].iter().position(|d| *d == facing);
                let opts = PlayerOptions {
                    creative: false,
                    crouching: true,
                    main_hand: held,
                    y_rot: yaw.unwrap_or(0) as f32 * 90.0,
                    ..Default::default()
                };
                let feet = [hit[0] + 3.5 * f.x as f64, hit[1] + 3.5 * f.y as f64 - 1.27, hit[2] + 3.5 * f.z as f64];
                let who = sim.add_player(feet, &opts);
                let used = acting(sim, q, "clicks", |s| s.player_use_item_on(who, Slot::MainHand, q, face, hit));
                leave(sim, who);
                Ok(!matches!(used, UseResult::Pass | UseResult::Fail))
            }
        }
    }

    /// The entity of type `id` nearest to the middle of `area` that is partly in it.
    pub fn nearest(&mut self, id: &str, area: Area) -> Result<Option<Target>> {
        let o = self.origin;
        let mut all: Vec<Target> = match &mut self.side {
            Side::Game { server, .. } => {
                let list = server.call("entities", json!({ "area": area_list(area, o), "nbt": true }))?;
                let seen = seen_in_game(&list, o)?;
                let uuids = list.as_array().into_iter().flatten().map(|e| e["uuid"].as_str().unwrap_or_default());
                let one = |(s, u): (Seen, &str)| Target {
                    health: number(s.get(&["Health"])),
                    id: s.id,
                    pos: s.pos,
                    who: Who::Game(u.into()),
                };
                seen.into_iter().zip(uuids).map(one).collect()
            }
            Side::Sim { sim, .. } => {
                let here = sim.entities().iter().filter(|e| e.alive && touches(e, area, o) && !is_player(e));
                here.map(|e| Target {
                    id: short(&sim.entity_type(e.uid).unwrap_or_default()),
                    pos: rel3(e.pos, o),
                    health: health(sim, e.uid),
                    who: Who::Sim(e.uid),
                })
                .collect()
            }
        };
        all.retain(|t| t.id == id);
        let (lo, hi) = (area.min, area.max);
        let mid = [(lo.x + hi.x + 1) as f64 / 2.0, (lo.y + hi.y + 1) as f64 / 2.0, (lo.z + hi.z + 1) as f64 / 2.0];
        let far = |t: &Target| (0..3).map(|k| (t.pos[k] - mid[k]).powi(2)).sum::<f64>();
        Ok(all.into_iter().min_by(|a, b| far(a).total_cmp(&far(b))))
    }

    /// Right-clicks an entity from above. Returns whether the click was used. The player is gone
    /// afterwards, so it does not ride or lead what it clicked.
    pub fn interact(&mut self, to: &Target, item: Option<&str>, sneak: bool) -> Result<bool> {
        let o = self.origin;
        match (&mut self.side, &to.who) {
            (Side::Game { server, .. }, Who::Game(uuid)) => {
                let r = server.call("use_entity", json!({ "uuid": uuid, "item": item, "sneak": sneak }))?;
                Ok(r["result"].as_str().is_some_and(|r| r != "pass" && r != "fail"))
            }
            (Side::Sim { sim, .. }, Who::Sim(uid)) => {
                let held = item.map(|i| sim.held(i));
                let opts = PlayerOptions { crouching: sneak, main_hand: held, ..Default::default() };
                let at = abs3(to.pos, o);
                let who = sim.add_player([at[0], at[1] + 2.5, at[2]], &opts);
                let by = |s: &mut Sim| s.player_interact(who, *uid, Slot::MainHand);
                let used = acting(sim, cell(at), "clicks an entity", by);
                leave(sim, who);
                Ok(used)
            }
            _ => bail!("the entity is of another world"),
        }
    }

    /// Hits an entity from the south with all strength. Returns the health it has then, where it
    /// has any.
    pub fn attack(&mut self, to: &Target, item: Option<&str>) -> Result<Option<f64>> {
        let o = self.origin;
        match (&mut self.side, &to.who) {
            (Side::Game { server, .. }, Who::Game(uuid)) => {
                let r = server.call("attack", json!({ "uuid": uuid, "item": item, "look": Dir::North }))?;
                let tag = r["nbt"].as_str().map(crate::decode_nbt).transpose()?;
                Ok(tag.and_then(|t| number(path(&t, &["Health"]))))
            }
            (Side::Sim { sim, .. }, Who::Sim(uid)) => {
                let held = item.map(|i| sim.held(i));
                let opts = PlayerOptions { main_hand: held, y_rot: 180.0, ..Default::default() };
                let at = abs3(to.pos, o);
                let who = sim.add_player([at[0], at[1], at[2] + 3.0], &opts);
                sim.ready_player_attack(who);
                // The game's bench player stands on nothing, so its swords do not sweep.
                sim.entities_mut_for_tests().iter_mut().filter(|e| e.uid == who).for_each(|e| e.on_ground = false);
                acting(sim, cell(at), "attacks an entity", |s| s.player_attack(who, *uid));
                let left = health(sim, *uid);
                leave(sim, who);
                Ok(left)
            }
            _ => bail!("the entity is of another world"),
        }
    }

    /// Where the simulator's bystander stands, if one was put there and is alive.
    pub fn bystander(&self) -> Option<[f64; 3]> {
        let Side::Sim { sim, player, .. } = &self.side else { return None };
        let who = (*player)?;
        sim.entities().iter().find(|e| e.uid == who && e.alive).map(|e| rel3(e.pos, self.origin))
    }

    /// Breaks a block as a survival player with an empty hand or `tool`. Returns whether it broke.
    pub fn mine(&mut self, p: Pos, tool: Option<&str>) -> Result<bool> {
        let o = self.origin;
        match &mut self.side {
            Side::Game { server, .. } => {
                Ok(server.call("mine", json!({ "pos": list(p, o), "tool": tool }))?["broken"] == true)
            }
            Side::Sim { sim, .. } => {
                let held = tool.map(|t| sim.held(t));
                Ok(acting(sim, p + o, "breaks the block", |s| s.mine_with(p + o, held.as_ref())))
            }
        }
    }

    /// `BlockEntity.setChanged` of the block at `p`.
    pub(crate) fn block_entity_changed(&mut self, p: Pos) -> Result<()> {
        let o = self.origin;
        match &mut self.side {
            Side::Game { server, .. } => _ = server.call("changed", json!({ "pos": list(p, o) }))?,
            Side::Sim { sim, .. } => sim.block_entity_changed(p + o),
        }
        Ok(())
    }

    /// What `ask` gets from the simulator that knows what items are: the game's side has an empty one.
    pub(crate) fn judge<T>(&mut self, ask: impl FnOnce(&mut Sim) -> T) -> T {
        match &mut self.side {
            Side::Game { .. } => ask(&mut Sim::new(self.data.clone(), Rules::detect(&self.data))),
            Side::Sim { sim, .. } => ask(sim),
        }
    }

    /// Runs a command, which must hold no relative place, and returns what the game answers or why
    /// the simulator's failed. A command that does not parse, or that the simulator cannot run, is
    /// an error.
    pub fn tell(&mut self, cmd: &str) -> Result<Option<String>> {
        let o = self.origin;
        match &mut self.side {
            Side::Game { server, .. } => {
                let said = server.call("command", json!({ "cmd": cmd }))?;
                let lines: Vec<&str> = said.as_array().into_iter().flatten().filter_map(|l| l.as_str()).collect();
                Ok((!lines.is_empty()).then(|| lines.join("; ")))
            }
            Side::Sim { sim, .. } => {
                let errors = sim.run_command(o, cmd);
                match errors.first() {
                    Some(e) if matches!(e.kind, ErrorKind::Failed) => Ok(Some(e.message.clone())),
                    Some(e) => bail!(
                        "`{cmd}`: {}{}",
                        e.message,
                        e.cursor.map_or(String::new(), |c| format!(" (at character {c})"))
                    ),
                    None => Ok(None),
                }
            }
        }
    }
}

fn stopped(stop: &Option<Arc<AtomicBool>>) -> Result<()> {
    match stop {
        Some(s) if s.load(Ordering::Relaxed) => bail!("stopped"),
        _ => Ok(()),
    }
}

/// `Sim::put`, with the change it makes in the watched area, which the simulator records none of and
/// the game's trace holds like every `Level.setBlock`.
fn put_seen(
    sim: &mut Sim,
    seen: &mut Vec<(Dimension, Event)>,
    watched: Option<Area>,
    p: Pos,
    id: StateId,
    origin: Pos,
) {
    let from = sim.get(p);
    sim.put(p, id);
    let to = sim.get(p);
    if from != to && watched.is_some_and(|a| a.contains(p)) {
        let before = sim.take_changes();
        let here = sim.dimension();
        seen.extend(before.iter().map(|c| (here, crate::event_of(sim.data(), c, origin))));
        let (name, q) = (|s| short(sim.data().name(s)), p - origin);
        seen.push((here, Event(sim.ticks_run(), "action".into(), q.x, q.y, q.z, name(from), name(to))));
    }
}

/// The part of an area that a dimension has room for; `None` where it is all above or below.
pub(crate) fn within_height(a: Area, d: Dimension) -> Option<Area> {
    let kind = d.kind();
    let (low, high) = (a.min.y.max(kind.min_y), a.max.y.min(kind.max_y()));
    (low <= high).then(|| Area::new(at(a.min.x, low, a.min.z), at(a.max.x, high, a.max.z)))
}

/// The dimensions of the bench server in the order they tick, as its `hello` lists them.
fn dimensions_of(hello: &Value) -> Result<Vec<Dimension>> {
    let all = [Dimension::Overworld, Dimension::TheNether, Dimension::TheEnd];
    let names = hello["levels"].as_array().context("no levels in hello")?;
    Ok(names.iter().filter_map(|n| all.into_iter().find(|d| n.as_str().map(short) == Some(short(d.id())))).collect())
}

const MANY_BLOCKS: &str = "gamerule max_block_modifications 100000000";

/// Runs a command in the game and notes what it answers, as a failure is only told there.
fn say(server: &mut Server, notes: &mut Vec<String>, cmd: &str) -> Result<()> {
    let note = format!("`{cmd}` answers {}", server.call("command", json!({ "cmd": cmd }))?);
    if !notes.contains(&note) {
        notes.push(note);
    }
    Ok(())
}

/// Clears a box a slab at a time, as a tall one in the nether is too much for one request. Its
/// chunks are loaded a strip at a time first, as making many takes the game long.
fn clear_all(server: &mut Server, area: Area, o: Pos) -> Result<()> {
    for z in (area.min.z..=area.max.z).step_by(32) {
        let strip = Area::new(at(area.min.x, area.min.y, z), at(area.max.x, area.min.y, area.max.z.min(z + 31)));
        server.call("clear", json!({ "area": area_list(strip, o) }))?;
    }
    let mut y = area.min.y;
    while y <= area.max.y {
        let top = area.max.y.min(y + 15);
        let slab = Area::new(at(area.min.x, y, area.min.z), at(area.max.x, top, area.max.z));
        server.call("clear", json!({ "area": area_list(slab, o) }))?;
        y = top + 1;
    }
    Ok(())
}

/// Puts barriers on the sides of a box, and over and under it, against the nether's own lava. One
/// that reaches the nether's roof stays open above, as spawning counts the highest block.
fn wall_off(server: &mut Server, notes: &mut Vec<String>, a: Area, o: Pos) -> Result<()> {
    say(server, notes, MANY_BLOCKS)?;
    let kind = Dimension::TheNether.kind();
    let (low, high) = (a.min, a.max);
    let mut sides = vec![
        (low, at(low.x, high.y, high.z)),
        (at(high.x, low.y, low.z), high),
        (low, at(high.x, high.y, low.z)),
        (at(low.x, low.y, high.z), high),
    ];
    if low.y + o.y > kind.min_y {
        sides.push((at(low.x, low.y - 1, low.z), at(high.x, low.y - 1, high.z)));
    }
    if high.y + o.y + 1 < kind.logical_height {
        sides.push((at(low.x, high.y + 1, low.z), at(high.x, high.y + 1, high.z)));
    }
    for (a, b) in sides {
        say(server, notes, &format!("fill {} {} barrier strict", text_of(a + o), text_of(b + o)))?;
    }
    Ok(())
}

/// What the bench's `entities` lists, placed from `o`.
pub fn seen_in_game(list: &Value, o: Pos) -> Result<Vec<Seen>> {
    let one = |e: &Value| -> Result<Seen> {
        let c = |i: usize| e["pos"][i].as_f64().with_context(|| format!("no place in {e}"));
        Ok(Seen {
            id: short(e["id"].as_str().context("no id")?),
            name: e["name"].as_str().unwrap_or_default().to_string(),
            pos: rel3([c(0)?, c(1)?, c(2)?], o),
            in_wall: e["in_wall"] == true,
            nbt: match e["nbt"].as_str() {
                Some(b) => crate::decode_nbt(b)?,
                None => Nbt::Compound(Default::default()),
            },
        })
    };
    list.as_array().context("not a list of entities")?.iter().map(one).collect()
}

/// As `Level.getEntities` picks them: the entity's box is partly inside the area.
fn touches(e: &rdk_sim::Entity, area: Area, o: Pos) -> bool {
    let (b, lo, hi) = (e.aabb(), area.min + o, area.max + o + Pos::new(1, 1, 1));
    let (lo, hi) = ([lo.x, lo.y, lo.z], [hi.x, hi.y, hi.z]);
    (0..3).all(|k| b[k] < hi[k] as f64 && b[k + 3] > lo[k] as f64)
}

fn living(sim: &mut Sim, who: u64) -> Option<&mut rdk_sim::Living> {
    sim.entities_mut_for_tests().iter_mut().find(|e| e.uid == who).and_then(|e| match &mut e.kind {
        rdk_sim::EntityKind::Living(l) => Some(&mut **l),
        _ => None,
    })
}

fn health(sim: &Sim, who: u64) -> Option<f64> {
    number(path(&sim.entity_data(who)?, &["Health"]))
}

/// Takes a player who did one thing out of the world again.
fn leave(sim: &mut Sim, who: u64) {
    sim.stop_riding(who);
    sim.entities_mut_for_tests().iter_mut().filter(|e| e.uid == who).for_each(|e| e.alive = false);
}

fn is_player(e: &rdk_sim::Entity) -> bool {
    matches!(&e.kind, rdk_sim::EntityKind::Living(l) if l.id == "minecraft:player")
}

/// The entities in an area at `o`, players left out, with what they save if `full`.
pub fn seen_in_sim(sim: &Sim, area: Area, o: Pos, full: bool) -> Vec<Seen> {
    let found = sim.entities().iter().filter(|e| e.alive && touches(e, area, o) && !is_player(e));
    found
        .map(|e| {
            let nbt = sim.entity_data(e.uid).unwrap_or(Nbt::Compound(Default::default()));
            Seen {
                id: short(&sim.entity_type(e.uid).unwrap_or_default()),
                name: text(path(&nbt, &["CustomName"])).unwrap_or_default().to_string(),
                pos: rel3(e.pos, o),
                in_wall: sim.in_wall(e.uid),
                nbt: if full { nbt } else { Nbt::Compound(Default::default()) },
            }
        })
        .collect()
}

/// Runs `f` as what a player `did` at `pos`, so that causes tell it.
fn acting<R>(sim: &mut Sim, pos: Pos, did: &str, f: impl FnOnce(&mut Sim) -> R) -> R {
    sim.begin_action(Some((pos, did)));
    let out = f(sim);
    sim.end_action();
    out
}

fn cell(at: [f64; 3]) -> Pos {
    let [x, y, z] = at.map(|c| c.floor() as i32);
    Pos::new(x, y, z)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `BlockAttachedEntity` reads `block_pos`, which files from before 1.21.5 do not have.
    #[test]
    fn what_hangs_on_a_block_is_told_where_it_is_pasted() {
        for old in ["TileX:812,TileY:70,TileZ:-33", "block_pos:[I;812,70,-33]"] {
            let tag = format!("{{Facing:5b,Pos:[812.03d,70.5d,-32.5d],UUID:[I;1,2,3,4],{old}}}");
            let nbt = Some(rdk_core::nbt::from_snbt(&tag).unwrap());
            let frame = rdk_core::Entity { id: "item_frame".into(), pos: [1.03125, 0.5, -0.5], uuid: None, nbt };
            let (tag, at) = pasted(&frame, Pos::new(10, 60, 10));
            assert_eq!(at, [11.03125, 60.5, 9.5]);
            let want = "{Facing:5b,id:\"minecraft:item_frame\",Pos:[11.03125d,60.5d,9.5d],block_pos:[I;11,60,9]}";
            assert_eq!(tag, rdk_core::nbt::from_snbt(want).unwrap(), "{old}");
        }
    }
}

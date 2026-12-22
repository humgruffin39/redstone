//! One way to work a world, on the real game and on the simulator: what [`scenarios`](crate::scenarios)
//! are written against.
//!
//! Positions are counted from [`ORIGIN`]; the world outside what a scenario sets is empty.

use crate::{Event, FLOW_MARGIN, NOON, ORIGIN, Start, TIME_PERIOD, encode_nbt, short};
use anyhow::{Context, Result, anyhow, bail};
use rdk_core::data::GameData;
use rdk_core::nbt::{Nbt, from_snbt, path};
use rdk_core::{Area, BlockState, Dir, Pos};
use rdk_real::Server;
use rdk_sim::{Dimension, ErrorKind, PlayerOptions, Rules, Sim};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::Arc;

/// The world a scenario starts in.
#[derive(Clone, Debug)]
pub struct Setup {
    pub dimension: Dimension,
    /// What is cleared first and watched for block changes.
    pub area: Area,
    pub clock: i64,
    pub random_tick_speed: i32,
    /// Whether mobs spawn by themselves, and the biome they do it by.
    pub spawning: Option<&'static str>,
}

impl Setup {
    /// The overworld at noon with no random ticks.
    pub fn new(min: (i32, i32, i32), max: (i32, i32, i32)) -> Setup {
        let p = |(x, y, z)| Pos::new(x, y, z);
        let area = Area::new(p(min), p(max));
        Setup { dimension: Dimension::Overworld, area, clock: NOON, random_tick_speed: 0, spawning: None }
    }
}

/// An entity as a scenario sees it.
#[derive(Clone, Debug)]
pub struct Seen {
    /// The type, without `minecraft:`.
    pub id: String,
    /// Its `CustomName`, which scenarios tell their entities by.
    pub name: String,
    pub pos: [f64; 3],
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
    Game {
        server: &'a mut Server,
        base: u64,
    },
    Sim {
        sim: Box<Sim>,
        data: Arc<GameData>,
        seed: u64,
        starts: VecDeque<Start>,
        player: Option<u64>,
        opener: Option<u64>,
    },
}

/// A world on one of the two sides.
pub struct World<'a> {
    side: Side<'a>,
    /// When each [`World::reset`] started, for the other side to start alike.
    pub starts: Vec<Start>,
    /// What the simulator could not copy, or what the game answered to commands.
    pub notes: Vec<String>,
    last: Option<Area>,
}

pub fn at(x: i32, y: i32, z: i32) -> Pos {
    Pos::new(x, y, z)
}

/// A place as a command or a tag takes it: `x y z` in the world.
pub fn abs(p: Pos) -> String {
    let p = p + ORIGIN;
    format!("{} {} {}", p.x, p.y, p.z)
}

fn abs3(p: [f64; 3]) -> [f64; 3] {
    [p[0] + ORIGIN.x as f64, p[1] + ORIGIN.y as f64, p[2] + ORIGIN.z as f64]
}

fn rel3(p: [f64; 3]) -> [f64; 3] {
    [p[0] - ORIGIN.x as f64, p[1] - ORIGIN.y as f64, p[2] - ORIGIN.z as f64]
}

fn list(p: Pos) -> Value {
    let p = p + ORIGIN;
    json!([p.x, p.y, p.z])
}

fn area_list(a: Area) -> Value {
    json!([list(a.min), list(a.max)])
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

impl<'a> World<'a> {
    pub fn game(server: &'a mut Server) -> World<'a> {
        World::of(Side::Game { server, base: 0 })
    }

    /// The simulator, drawing from `seed` and starting each [`World::reset`] when `starts` says.
    pub fn sim(data: Arc<GameData>, seed: u64, starts: Vec<Start>) -> World<'static> {
        let sim = Box::new(Sim::new(data.clone(), Rules::detect(&data)));
        World::of(Side::Sim { sim, data, seed, starts: starts.into(), player: None, opener: None })
    }

    fn of(side: Side<'a>) -> World<'a> {
        World { side, starts: Vec::new(), notes: Vec::new(), last: None }
    }

    /// Whether this is the simulator.
    pub fn is_sim(&self) -> bool {
        matches!(self.side, Side::Sim { .. })
    }

    /// Clears the world and starts it as `setup` says.
    pub fn reset(&mut self, setup: &Setup) -> Result<()> {
        self.keep_notes();
        let start = match &mut self.side {
            Side::Game { server, base } => {
                server.call("player", json!({}))?;
                let notes = &mut self.notes;
                for rule in ["spawn_mobs", "spawn_monsters"] {
                    say(server, notes, &format!("gamerule {rule} false"))?;
                }
                // What the scenario before left, in the dimension it was in.
                let m = Pos::new(FLOW_MARGIN, 0, FLOW_MARGIN);
                if let Some(a) = self.last {
                    // Whatever flew or fell out of it goes too.
                    let far = Pos::new(64, 256, 64);
                    server.call("remove", json!({ "area": area_list(Area::new(a.min - far, a.max + far)) }))?;
                    clear_all(server, Area::new(a.min - m, a.max + m))?;
                }
                server.call("dimension", json!({ "dimension": setup.dimension.id() }))?;
                let all = Area::new(setup.area.min - m, setup.area.max + m);
                clear_all(server, all)?;
                if setup.dimension == Dimension::TheNether {
                    wall_off(server, notes, all)?;
                }
                if let Some(biome) = setup.spawning {
                    say(server, notes, MANY_BLOCKS)?;
                    let (a, b) = (abs(setup.area.min), abs(setup.area.max));
                    say(server, notes, &format!("fillbiome {a} {b} minecraft:{biome}"))?;
                    // Nothing spawns near the world's spawn point, which the simulator does not know.
                    say(server, notes, "setworldspawn 100000 100 100000")?;
                }
                let now = server.call("hello", Value::Null)?["game_time"].as_u64().context("no game time in hello")?;
                server.call("tick", json!({ "n": now.next_multiple_of(TIME_PERIOD) - now }))?;
                server.call("start", json!({ "clock": setup.clock, "random_tick_speed": setup.random_tick_speed }))?;
                server.call("watch", json!({ "areas": [area_list(setup.area)] }))?;
                let hello = server.call("hello", Value::Null)?;
                *base = hello["tick"].as_u64().context("no tick in hello")?;
                Start { game_time: now.next_multiple_of(TIME_PERIOD), clock: setup.clock }
            }
            Side::Sim { sim, data, seed, starts, player, opener } => {
                let mut rules = Rules::detect(data);
                rules.set_dimension(data, setup.dimension);
                rules.random_tick_speed = setup.random_tick_speed;
                if let Some(biome) = setup.spawning {
                    rules.natural_spawning = true;
                    if !rules.set_biome(data, biome) {
                        bail!("the game data has no biome {biome}");
                    }
                }
                **sim = Sim::new(data.clone(), rules);
                // Another seed each time, so that repeated fixtures draw anew.
                sim.seed(*seed + 1000 * self.starts.len() as u64);
                let start = starts.pop_front().unwrap_or(Start { game_time: TIME_PERIOD, clock: setup.clock });
                sim.start_at(start.game_time, start.clock);
                sim.watch(vec![Area::new(setup.area.min + ORIGIN, setup.area.max + ORIGIN)]);
                (*player, *opener) = (None, None);
                start
            }
        };
        self.last = Some(setup.area);
        self.starts.push(start);
        for rule in ["spawn_mobs", "spawn_monsters"] {
            self.command(&format!("gamerule {rule} {}", setup.spawning.is_some()))?;
        }
        Ok(())
    }

    fn keep_notes(&mut self) {
        if let Side::Sim { sim, .. } = &mut self.side {
            for n in sim.take_notes() {
                let note = format!("{}: {}", n.block, n.what);
                if !self.notes.contains(&note) {
                    self.notes.push(note);
                }
            }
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
        match &mut self.side {
            Side::Game { server, .. } => {
                let mut out = Vec::new();
                for (p, state, tag) in blocks {
                    let q = *p + ORIGIN;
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
                    sim.put(*p + ORIGIN, id);
                    if !tag.is_empty() {
                        sim.load_block_entity(*p + ORIGIN, from_snbt(tag)?);
                        sim.block_entity_changed(*p + ORIGIN);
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
        match &mut self.side {
            Side::Game { server, .. } => {
                let q = p + ORIGIN;
                server.call("set", json!({ "blocks": [[q.x, q.y, q.z, state]], "update": true }))?;
            }
            Side::Sim { sim, .. } => {
                let id = sim.data().id_of(&BlockState::parse(state)?)?;
                sim.set(p + ORIGIN, id);
            }
        }
        Ok(())
    }

    /// The block at `p`, without `minecraft:`.
    pub fn block(&mut self, p: Pos) -> Result<String> {
        Ok(match &mut self.side {
            Side::Game { server, .. } => {
                let got = server.call("get", json!({ "area": area_list(Area::point(p)), "block_entities": false }))?;
                short(got["palette"][0].as_str().context("no block in get")?)
            }
            Side::Sim { sim, .. } => short(sim.data().name(sim.get(p + ORIGIN))),
        })
    }

    /// What the block entity at `p` saves.
    pub fn block_tag(&mut self, p: Pos) -> Result<Option<Nbt>> {
        Ok(match &mut self.side {
            Side::Game { server, .. } => {
                let got = server.call("get", json!({ "area": area_list(Area::point(p)) }))?;
                got["block_entities"][0][3].as_str().map(crate::decode_nbt).transpose()?
            }
            Side::Sim { sim, .. } => sim.block_entity_data(p + ORIGIN),
        })
    }

    /// Clicks the middle of a face of a block with an empty hand, looking straight at it.
    pub fn use_block(&mut self, p: Pos, face: Dir) -> Result<()> {
        match &mut self.side {
            Side::Game { server, .. } => {
                server.call("use", json!({ "pos": list(p), "face": face, "look": face.opposite() }))?;
            }
            Side::Sim { sim, .. } => {
                let (q, f) = (p + ORIGIN, Pos::new(0, 0, 0).offset(face));
                let on = |c: i32, d: i32| c as f64 + 0.5 + d as f64 * 0.5;
                let facing = if face.is_horizontal() { face.opposite() } else { Dir::South };
                sim.use_block_on(q, face, [on(q.x, f.x), on(q.y, f.y), on(q.z, f.z)], facing);
            }
        }
        Ok(())
    }

    /// Opens or closes the lid of the container at `p`, as a player at its menu does.
    pub fn open(&mut self, p: Pos, open: bool) -> Result<()> {
        match &mut self.side {
            Side::Game { server, .. } => {
                server.call("open", json!({ "pos": list(p), "open": open }))?;
            }
            Side::Sim { sim, opener, .. } => {
                if open {
                    // Beside the box and in reach of it, in nobody's way.
                    let near = abs3([p.x as f64 + 0.5, p.y as f64, p.z as f64 + 3.5]);
                    let flying = PlayerOptions { creative: true, flying: true, ..Default::default() };
                    let who = sim.add_player(near, &flying);
                    if !sim.player_open_container(who, p + ORIGIN) {
                        bail!("the simulator's player cannot open the container at {p:?}");
                    }
                    *opener = Some(who);
                } else if let Some(who) = opener.take() {
                    sim.player_close_container(who);
                }
            }
        }
        Ok(())
    }

    /// Loads an entity with its feet at `pos` from its tag as text.
    pub fn summon(&mut self, id: &str, pos: [f64; 3], tag: &str) -> Result<()> {
        match &mut self.side {
            Side::Game { server, .. } => {
                server.call("summon", json!({ "entity": id, "pos": abs3(pos), "snbt": tag }))?;
            }
            Side::Sim { sim, .. } => {
                let Nbt::Compound(mut m) = from_snbt(tag)? else { bail!("not a compound: {tag}") };
                m.insert("id".into(), Nbt::String(format!("minecraft:{id}")));
                sim.load_entity(&Nbt::Compound(m), Some(abs3(pos))).ok_or_else(|| anyhow!("cannot make {id}"))?;
            }
        }
        Ok(())
    }

    /// Puts the one player there is at `pos`, in creative or survival mode; it stays still.
    pub fn player(&mut self, pos: [f64; 3], creative: bool) -> Result<()> {
        match &mut self.side {
            Side::Game { server, .. } => {
                let mode = if creative { "creative" } else { "survival" };
                server.call("player", json!({ "pos": abs3(pos), "mode": mode }))?;
            }
            Side::Sim { sim, player, .. } => {
                *player = Some(sim.add_player(abs3(pos), &PlayerOptions { creative, ..Default::default() }));
            }
        }
        Ok(())
    }

    /// Runs a command, which must hold no relative place.
    pub fn command(&mut self, cmd: &str) -> Result<()> {
        match &mut self.side {
            Side::Game { server, .. } => say(server, &mut self.notes, cmd)?,
            Side::Sim { sim, .. } => {
                let errors = sim.run_command(ORIGIN, cmd);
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
        match &mut self.side {
            Side::Game { server, .. } => {
                server.call("structure", json!({ "structure": id, "area": area_list(area) }))?;
            }
            Side::Sim { sim, .. } => {
                sim.add_generated_structure(id, vec![Area::new(area.min + ORIGIN, area.max + ORIGIN)]);
            }
        }
        Ok(())
    }

    /// Starts a raid at `p` as a raid omen of `level` does.
    pub fn start_raid(&mut self, p: Pos, level: i32) -> Result<()> {
        match &mut self.side {
            Side::Game { server, .. } => {
                server.call("raid", json!({ "pos": list(p), "omen": level }))?;
            }
            Side::Sim { sim, .. } => {
                // A player for the omen alone, who is gone before anything ticks.
                let who = sim.add_player(abs3([p.x as f64, p.y as f64, p.z as f64]), &PlayerOptions::default());
                sim.start_raid(who, p + ORIGIN, level);
                sim.entities_mut_for_tests().iter_mut().filter(|e| e.uid == who).for_each(|e| e.alive = false);
            }
        }
        Ok(())
    }

    /// The raid at `p`, if one is going on or has just ended.
    pub fn raid(&mut self, p: Pos) -> Result<Option<RaidSeen>> {
        Ok(match &mut self.side {
            Side::Game { server, .. } => {
                let r = server.call("raid", json!({ "pos": list(p) }))?;
                let num = |k: &str| r[k].as_i64().with_context(|| format!("no {k} in {r}"));
                if r.is_null() {
                    None
                } else {
                    Some(RaidSeen { wave: num("wave")?, alive: num("alive")?, victory: r["victory"] == true })
                }
            }
            Side::Sim { sim, .. } => sim.raid_at(p + ORIGIN).map(|r| RaidSeen {
                wave: r.groups_spawned as i64,
                alive: r.raiders_alive() as i64,
                victory: r.is_victory(),
            }),
        })
    }

    /// Lets the game run.
    pub fn tick(&mut self, n: u32) -> Result<()> {
        match &mut self.side {
            Side::Game { server, .. } => {
                server.call("tick", json!({ "n": n }))?;
            }
            Side::Sim { sim, .. } => sim.run(n as u64),
        }
        Ok(())
    }

    /// Lets the game run `n` ticks and looks at the entities in `area` after every `every`th.
    /// With `full`, what they save is there too.
    pub fn sample(&mut self, n: u32, every: u32, area: Area, full: bool) -> Result<Vec<Vec<Seen>>> {
        match &mut self.side {
            Side::Game { server, .. } => {
                let sample = json!({ "area": area_list(area), "every": every, "nbt": full });
                let r = server.call("tick", json!({ "n": n, "sample": sample }))?;
                r["samples"].as_array().context("no samples")?.iter().map(seen_in_game).collect()
            }
            Side::Sim { sim, .. } => {
                let mut out = Vec::new();
                for t in 1..=n {
                    sim.run(1);
                    if t % every == 0 {
                        out.push(seen_in_sim(sim, area, full));
                    }
                }
                Ok(out)
            }
        }
    }

    /// The entities in an area now, players left out, with what they save.
    pub fn entities(&mut self, area: Area) -> Result<Vec<Seen>> {
        match &mut self.side {
            Side::Game { server, .. } => {
                seen_in_game(&server.call("entities", json!({ "area": area_list(area), "nbt": true }))?)
            }
            Side::Sim { sim, .. } => Ok(seen_in_sim(sim, area, true)),
        }
    }

    /// Takes every entity but players out of an area, with nothing dropped.
    pub fn remove_entities(&mut self, area: Area) -> Result<()> {
        match &mut self.side {
            Side::Game { server, .. } => {
                server.call("remove", json!({ "area": area_list(area) }))?;
            }
            Side::Sim { sim, .. } => {
                for e in sim.entities_mut_for_tests() {
                    if touches(e, area) && !is_player(e) {
                        e.alive = false;
                    }
                }
            }
        }
        Ok(())
    }

    /// The block changes since the last call or the start, counted from [`ORIGIN`] and the start.
    pub fn changes(&mut self) -> Result<Vec<Event>> {
        match &mut self.side {
            Side::Game { server, base } => {
                let trace = server.call("trace", Value::Null)?;
                crate::events_of(&trace, *base)
            }
            Side::Sim { sim, .. } => {
                let changes = sim.take_changes();
                Ok(changes.iter().map(|c| crate::event_of(sim.data(), c)).collect())
            }
        }
    }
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
fn clear_all(server: &mut Server, area: Area) -> Result<()> {
    for z in (area.min.z..=area.max.z).step_by(32) {
        let strip = Area::new(at(area.min.x, area.min.y, z), at(area.max.x, area.min.y, area.max.z.min(z + 31)));
        server.call("clear", json!({ "area": area_list(strip) }))?;
    }
    let mut y = area.min.y;
    while y <= area.max.y {
        let top = area.max.y.min(y + 15);
        let slab = Area::new(at(area.min.x, y, area.min.z), at(area.max.x, top, area.max.z));
        server.call("clear", json!({ "area": area_list(slab) }))?;
        y = top + 1;
    }
    Ok(())
}

/// Puts barriers on the sides of a box, and over and under it, against the nether's own lava. One
/// that reaches the nether's roof stays open above, as spawning counts the highest block.
fn wall_off(server: &mut Server, notes: &mut Vec<String>, a: Area) -> Result<()> {
    say(server, notes, MANY_BLOCKS)?;
    let kind = Dimension::TheNether.kind();
    let (low, high) = (a.min, a.max);
    let mut sides = vec![
        (low, at(low.x, high.y, high.z)),
        (at(high.x, low.y, low.z), high),
        (low, at(high.x, high.y, low.z)),
        (at(low.x, low.y, high.z), high),
    ];
    if low.y + ORIGIN.y > kind.min_y {
        sides.push((at(low.x, low.y - 1, low.z), at(high.x, low.y - 1, high.z)));
    }
    if high.y + ORIGIN.y + 1 < kind.logical_height {
        sides.push((at(low.x, high.y + 1, low.z), at(high.x, high.y + 1, high.z)));
    }
    for (a, b) in sides {
        say(server, notes, &format!("fill {} {} barrier strict", abs(a), abs(b)))?;
    }
    Ok(())
}

fn seen_in_game(list: &Value) -> Result<Vec<Seen>> {
    let one = |e: &Value| -> Result<Seen> {
        let c = |i: usize| e["pos"][i].as_f64().with_context(|| format!("no place in {e}"));
        Ok(Seen {
            id: short(e["id"].as_str().context("no id")?),
            name: e["name"].as_str().unwrap_or_default().to_string(),
            pos: rel3([c(0)?, c(1)?, c(2)?]),
            nbt: match e["nbt"].as_str() {
                Some(b) => crate::decode_nbt(b)?,
                None => Nbt::Compound(Default::default()),
            },
        })
    };
    list.as_array().context("not a list of entities")?.iter().map(one).collect()
}

/// As `Level.getEntities` picks them: the entity's box is partly inside the area.
fn touches(e: &rdk_sim::Entity, area: Area) -> bool {
    let (b, lo, hi) = (e.aabb(), area.min + ORIGIN, area.max + ORIGIN + Pos::new(1, 1, 1));
    let (lo, hi) = ([lo.x, lo.y, lo.z], [hi.x, hi.y, hi.z]);
    (0..3).all(|k| b[k] < hi[k] as f64 && b[k + 3] > lo[k] as f64)
}

fn is_player(e: &rdk_sim::Entity) -> bool {
    matches!(&e.kind, rdk_sim::EntityKind::Living(l) if l.id == "minecraft:player")
}

fn seen_in_sim(sim: &Sim, area: Area, full: bool) -> Vec<Seen> {
    let found = sim.entities().iter().filter(|e| e.alive && touches(e, area) && !is_player(e));
    found
        .map(|e| {
            let nbt = sim.entity_data(e.uid).unwrap_or(Nbt::Compound(Default::default()));
            Seen {
                id: short(&sim.entity_type(e.uid).unwrap_or_default()),
                name: text(path(&nbt, &["CustomName"])).unwrap_or_default().to_string(),
                pos: rel3(e.pos),
                nbt: if full { nbt } else { Nbt::Compound(Default::default()) },
            }
        })
        .collect()
}

//! Flying machines set off on the game and on the simulator, change by change and by how fast they
//! go. A machine without an input does nothing by itself, so pasting it proves nothing. Needs Java,
//! so the comparison is ignored by default:
//!
//! `cargo test -p rdk-conform --test machines_live -- --ignored --nocapture --test-threads=1`
//!
//! `RDK_ONLY` keeps machines whose name contains one of its parts, separated by commas.
//!
//! The machines are in `tests/machines`: the `FM-` ones from the catalogue `KK-mp4/fmdb`, with the
//! speed it names, the others from the cases of `Dryhb/Lean-MineCraft-Model` (MIT), with the state
//! those end in. A speed counts blocks along every axis, so a step of 2 and 1 is 3 blocks.

use rdk_conform::bench::{Event, Setup, Start, World, abs, compare};
use rdk_conform::game_data;
use rdk_core::{Area, BlockState, Pos, Volume};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

mod bench_server;
use bench_server::{PROFILE, server};

/// How far around a machine the changes are watched.
const FAR: i32 = 40;

#[derive(Deserialize)]
struct Machine {
    name: String,
    /// Blocks per second in the catalogue.
    speed: Option<f64>,
    /// Whether the simulator flies it at that speed from every start.
    #[serde(default)]
    flies: bool,
    /// How long to run it, where its speed does not tell.
    ticks: Option<u32>,
    size: Pos,
    palette: Vec<BlockState>,
    /// By y, then z, one character for each x: `.` for the first state of the palette, then letters.
    layers: Vec<Vec<String>>,
    /// Ways to set it off.
    starts: Vec<Vec<Act>>,
    /// Where the expected end differs from the machine as it stands, from the lowest corner.
    end: Option<Vec<(i32, i32, i32, BlockState)>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case", tag = "do")]
enum Act {
    /// A block put into a free place and taken away at once, which updates its neighbours.
    Touch { at: Pos },
    /// An observer set to the state it has. `BlockInput.place` shapes it by its neighbours first,
    /// which starts its signal.
    Fire { at: Pos },
}

/// What a run came to.
struct Flight {
    events: Vec<Event>,
    /// How far everything that changes has moved once it repeats, and after how many ticks.
    beat: Option<(Pos, usize)>,
    /// The first tick after the start that ends in the expected state, which may be the one it began in.
    met: Option<u64>,
}

fn machines() -> Vec<Machine> {
    let only = std::env::var("RDK_ONLY").unwrap_or_default();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/machines");
    let mut paths: Vec<_> = std::fs::read_dir(dir).expect("machines").map(|e| e.expect("entry").path()).collect();
    paths.sort();
    let read = |p: &std::path::PathBuf| {
        let text = std::fs::read_to_string(p).expect("machine");
        serde_json::from_str::<Machine>(&text).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    };
    paths.iter().map(read).filter(|m| only.split(',').any(|o| m.name.contains(o))).collect()
}

impl Machine {
    fn volume(&self) -> Volume {
        let mut v = Volume::new(Area::at(Pos::ZERO, self.size));
        let marks: Vec<char> = ".abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ".chars().collect();
        for (y, layer) in self.layers.iter().enumerate() {
            for (z, row) in layer.iter().enumerate() {
                for (x, c) in row.chars().enumerate() {
                    let state = &self.palette[marks.iter().position(|m| *m == c).expect("a known mark")];
                    v.set(Pos::new(x as i32, y as i32, z as i32), state.clone());
                }
            }
        }
        v
    }

    /// Long enough for 30 blocks at the expected speed, which stays within what is watched.
    fn ticks(&self) -> u32 {
        self.ticks.unwrap_or(self.speed.map_or(200, |s| (600.0 / s) as u32))
    }

    fn fly(&self, world: &mut World, start: &[Act]) -> Flight {
        let (s, v) = (self.size, self.volume());
        world.reset(&Setup::new((-FAR, -FAR, -FAR), (s.x + FAR, s.y + FAR, s.z + FAR))).expect("reset");
        assert_eq!(world.paste(&v).expect("paste"), Vec::<String>::new(), "{}", self.name);
        world.changes().expect("changes");
        for act in start {
            match act {
                Act::Touch { at } => {
                    world.set(*at, "glass").expect("set");
                    world.set(*at, "air").expect("set");
                }
                Act::Fire { at } => {
                    let state = v.get(*at).full();
                    world.command(&format!("setblock {} {state}", abs(*at))).expect("setblock");
                }
            }
        }
        world.tick(self.ticks()).expect("tick");
        let events = world.changes().expect("changes");
        let (beat, met) = (beat(&events, self.ticks() as usize), self.meets(&v, &events));
        Flight { events, beat, met }
    }

    fn meets(&self, v: &Volume, events: &[Event]) -> Option<u64> {
        let text = |s: &BlockState| s.full().trim_start_matches("minecraft:").to_string();
        let mut now: Blocks = v.solid().map(|(p, s)| (key(p), text(s))).collect();
        let mut end = lowered(&now);
        for (x, y, z, s) in self.end.as_ref()? {
            put(&mut end, Pos::new(*x, *y, *z), &text(s));
        }
        for tick in events.chunk_by(|a, b| a.0 == b.0) {
            for e in tick {
                put(&mut now, Pos::new(e.2, e.3, e.4), &e.6);
            }
            if tick[0].0 > 0 && now.len() == end.len() && lowered(&now) == end {
                return Some(tick[0].0);
            }
        }
        None
    }
}

type Blocks = BTreeMap<[i32; 3], String>;

fn key(p: Pos) -> [i32; 3] {
    [p.x, p.y, p.z]
}

fn put(blocks: &mut Blocks, p: Pos, state: &str) {
    if state.ends_with("air") {
        blocks.remove(&key(p));
    } else {
        blocks.insert(key(p), state.to_string());
    }
}

/// The blocks counted from their lowest corner.
fn lowered(blocks: &Blocks) -> Blocks {
    let low = [0, 1, 2].map(|i| blocks.keys().map(|k| k[i]).min().unwrap_or(0));
    blocks.iter().map(|(k, s)| ([k[0] - low[0], k[1] - low[1], k[2] - low[2]], s.clone())).collect()
}

/// The shortest time after which the changes repeat elsewhere, by the last three such times. What a
/// machine leaves behind does not change and does not count.
fn beat(events: &[Event], ticks: usize) -> Option<(Pos, usize)> {
    type Tick<'a> = Option<(Pos, Vec<(Pos, &'a str)>)>;
    let mut seen: Vec<Tick> = vec![None; ticks + 1];
    for tick in events.chunk_by(|a, b| a.0 == b.0) {
        let at = |e: &Event| Pos::new(e.2, e.3, e.4);
        let low = |f: fn(Pos) -> i32| tick.iter().map(|e| f(at(e))).min().unwrap_or(0);
        let low = Pos::new(low(|p| p.x), low(|p| p.y), low(|p| p.z));
        let mut all: Vec<_> = tick.iter().map(|e| (at(e) - low, e.6.as_str())).collect();
        // The game goes through moved blocks in the order of a `HashMap`, which depends on where they are.
        all.sort_by_key(|(p, s)| (key(*p), *s));
        seen[tick[0].0 as usize] = Some((low, all));
    }
    let n = seen.len();
    (1..=n / 3).find_map(|t| {
        let mut moved = None;
        for k in 1..=2 * t {
            match (&seen[n - k], &seen[n - k - t]) {
                (None, None) => {}
                (Some(a), Some(b)) if a.1 == b.1 && moved.is_none_or(|m| m == a.0 - b.0) => moved = Some(a.0 - b.0),
                _ => return None,
            }
        }
        moved.filter(|m| *m != Pos::ZERO).map(|m| (m, t))
    })
}

impl Flight {
    fn speed(&self) -> Option<f64> {
        self.beat.map(|(m, t)| f64::from(m.x.abs() + m.y.abs() + m.z.abs()) * 20.0 / t as f64)
    }

    fn told(&self) -> String {
        let last = self.events.last().map_or(0, |e| e.0);
        let goes = match (self.beat, self.speed()) {
            (Some((m, t)), Some(s)) => format!("moves {m:?} every {t} ticks, {s:.3} blocks/s"),
            _ => format!("does not fly on, last change at tick {last}"),
        };
        let met = self.met.map_or(String::new(), |t| format!(", in the expected state at tick {t}"));
        format!("{} changes, {goes}{met}", self.events.len())
    }

    /// Whether it goes at `speed`, which the catalogue gives to three places.
    fn goes_at(&self, speed: f64) -> bool {
        self.speed().is_some_and(|s| (s - speed).abs() < 0.001)
    }
}

/// The simulator flies the machines it is known to at their catalogue speeds, by a start of the
/// kind the others are tried with.
#[test]
fn known_machines_fly_at_their_speed() {
    let data = game_data(PROFILE).expect("game data");
    let known: Vec<_> = machines().into_iter().filter(|m| m.flies).collect();
    assert!(known.len() >= 4 || std::env::var("RDK_ONLY").is_ok());
    for m in known {
        let mut world = World::sim(data.clone(), 1, vec![]);
        let runs: Vec<_> = m.starts.iter().map(|s| m.fly(&mut world, s)).collect();
        let told: Vec<_> = runs.iter().map(Flight::told).collect();
        assert!(runs.iter().all(|f| f.goes_at(m.speed.expect("a speed"))), "{}: {told:#?}", m.name);
    }
}

/// Sets every machine off in every way on the game, twice, and on the simulator, and prints how
/// each flies before it fails for any that part.
#[test]
#[ignore]
fn machines_fly_as_in_the_game() {
    let data = game_data(PROFILE).expect("game data");
    let machines = machines();
    let mut server = server();
    let mut world = World::game(&mut server, data.clone());
    let mut runs: Vec<(&Machine, &Vec<Act>, Flight, Flight, Start)> = Vec::new();
    for m in &machines {
        for start in &m.starts {
            let at = world.starts.len();
            let (a, b) = (m.fly(&mut world, start), m.fly(&mut world, start));
            runs.push((m, start, a, b, world.starts[at]));
        }
    }
    drop(world);
    server.stop();
    let mut bad = Vec::new();
    for (m, start, game, again, at) in &runs {
        let sim = m.fly(&mut World::sim(data.clone(), 1, vec![*at]), start);
        println!("{} {start:?}, expected {:?} blocks/s", m.name, m.speed);
        println!("  game: {}\n  sim:  {}", game.told(), sim.told());
        if m.flies && !game.goes_at(m.speed.expect("a speed")) {
            bad.push(format!("{} {start:?} does not fly at its speed in the game", m.name));
        }
        if let Some(d) = compare(&game.events, &again.events) {
            println!("  the game itself runs it two ways: {d}");
        } else if let Some(d) = compare(&game.events, &sim.events) {
            println!("  {d}");
            bad.push(format!("{} {start:?}: {d}", m.name));
        }
    }
    println!("{} of {} runs part", bad.len(), runs.len());
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

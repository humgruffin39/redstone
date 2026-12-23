//! Whether a machine does the same however it is put down and whatever happens around it.
//!
//! [`check`] runs a [`Trial`] once as it is, then under many [`Condition`]s: turned, mirrored,
//! elsewhere, with other random numbers, at another time, with an action early or late, with the
//! server restarted halfway. It tells which conditions break it, each cut down to what matters,
//! and where the run first leaves the plain one.
//!
//! Two runs are compared by the blocks as each tick leaves them, not by the order of changes
//! within a tick: that order follows directions and positions even in a machine that does not
//! care. Everything is told in the trial's own positions, facing and ticks.

use crate::{Check, Event, Expect, Op, Setup, Stand, Vigil, World, short, slots_of};
use anyhow::{Context, Result, bail};
use rdk_core::data::GameData;
use rdk_core::nbt::{from_snbt, to_snbt};
use rdk_core::transform::{self, Mirror, Placement, Rotation, Style, Turn};
use rdk_core::{Area, BlockState, Dir, Entity, Pos, Volume};
use rdk_sim::{ChunkRules, ChunkSystem, Forgotten, Restart};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// What is tried: a build and what is done to it.
#[derive(Clone)]
pub struct Trial {
    /// Its area must hold the build and everything the build moves.
    pub setup: Setup,
    /// The build at rest: it is pasted, so ticks it had scheduled are gone.
    pub build: Option<Arc<Volume>>,
    /// What to do, with the ticks between and after.
    pub ops: Vec<Op>,
    /// What must hold at the end. An `until` that runs out fails too.
    pub checks: Vec<Check>,
    /// What must come true after the operations and go on being so, before `checks` are asked.
    pub expects: Vec<Expect>,
    /// Whether the blocks must also go through the same states at the same ticks, and the
    /// containers and entities be the same at the end.
    pub same: bool,
    /// Where they must; everywhere if empty.
    pub same_in: Vec<Area>,
    pub seed: u64,
}

impl Trial {
    /// Compares with the plain run where there are no checks.
    pub fn new(setup: Setup, build: Option<Arc<Volume>>, ops: Vec<Op>, checks: Vec<Check>) -> Trial {
        let same = checks.is_empty();
        Trial { setup, build, ops, checks, expects: Vec::new(), same, same_in: Vec::new(), seed: 0 }
    }

    /// Tries what stands in `w` now in the area of `setup`. Refused while it still has scheduled
    /// ticks, which a copy would lose: build what never rests, such as a clock, with operations.
    pub fn of(w: &mut World, setup: Setup, ops: Vec<Op>, checks: Vec<Check>) -> Result<Trial> {
        let o = w.origin();
        if w.dimensions().len() > 1 {
            bail!("a copy holds one dimension: build a world that has them all with operations");
        }
        if let Some(sim) = w.simulator() {
            let waiting = sim.unsettled().into_iter().filter(|p| setup.area.contains(*p - o)).count();
            if waiting > 0 {
                bail!(
                    "{waiting} scheduled ticks or block events are waiting there: let it settle, or build it with operations"
                );
            }
        }
        let mut build = w.volume(setup.area)?;
        // Entities remember places of the world; those in the build go with it.
        let area = Area::new(setup.area.min + o, setup.area.max + o);
        move_places(&mut build, &|p| if area.contains(p) { p - o } else { p });
        Ok(Trial::new(setup, Some(Arc::new(build)), ops, checks))
    }
}

/// An action done `by` ticks later, or earlier if negative, with all that follows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Late {
    /// The place in [`Trial::ops`].
    pub op: usize,
    pub by: i32,
}

/// The build is not looked after for `ticks` ticks from the end of tick `after` on, counted as the
/// plain run counts, and what is done after that waits as long.
///
/// Before and after, every chunk of the build runs. Meanwhile only the chunk `near` stays, counted
/// from the lowest chunk of the build: the chunks beside it tick blocks but no entities, the next
/// are loaded but nothing in them runs, and those further away are saved and unloaded. With none,
/// all of the build is unloaded.
///
/// What was going on goes on a tick sooner or later than it left off, which is how the game is, so
/// the run is held against the plain one by its end alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Away {
    pub after: u32,
    pub ticks: u32,
    #[serde(default)]
    pub near: Option<(i32, i32)>,
}

/// How a run differs from the plain one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Condition {
    /// About the lowest corner of the trial's area.
    pub turn: Turn,
    pub shift: Pos,
    /// Added to the trial's seed.
    pub seed: u64,
    /// Ticks of game time that pass first; the time of day stays.
    pub start: u32,
    pub late: Option<Late>,
    /// The server restarts after this tick. The random numbers go on as they were, so that
    /// `seed` alone tells what they matter for.
    pub restart: Option<u32>,
    /// The order the chunks load in after the restart: 0 by their coordinates, another number a
    /// shuffle.
    pub order: u64,
    pub away: Option<Away>,
    /// Whose code unloads the chunks for `away`; the profile's if none. [`check`] tries both.
    pub system: Option<ChunkSystem>,
    /// The End ticks before the Nether; see [`Setup::end_first`].
    pub end_first: bool,
}

/// One of the [`Axes`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Turn,
    Move,
    Seed,
    Start,
    Late,
    Restart,
    Unload,
}

impl Kind {
    /// In the order of [`Axes`].
    const ALL: [Kind; 7] = [Kind::Turn, Kind::Move, Kind::Seed, Kind::Start, Kind::Late, Kind::Restart, Kind::Unload];
}

/// One thing a [`Condition`] changes.
const FACTORS: [&str; 11] = ["turn", "mirror", "x", "y", "z", "seed", "start", "late", "restart", "away", "levels"];

impl Condition {
    fn value(&self, factor: &str) -> Option<String> {
        let by = |n: i32| (n != 0).then(|| format!("{n:+}"));
        match factor {
            "turn" => (self.turn.rotation != Rotation::None).then(|| {
                match self.turn.rotation {
                    Rotation::Cw180 => "180",
                    Rotation::Ccw90 => "270",
                    _ => "90",
                }
                .into()
            }),
            "mirror" => {
                (self.turn.mirror != Mirror::None).then(|| if self.turn.mirror == Mirror::X { "x" } else { "z" }.into())
            }
            "x" => by(self.shift.x),
            "y" => by(self.shift.y),
            "z" => by(self.shift.z),
            "seed" => by(self.seed as i32),
            "start" => by(self.start as i32),
            "late" => self.late.filter(|l| l.by != 0).map(|l| format!("op {} by {:+}", l.op, l.by)),
            "restart" => self.restart.map(|t| {
                let order = if self.order == 0 { String::new() } else { format!(", chunk order {}", self.order) };
                format!("after tick {t}{order}")
            }),
            "levels" => self.end_first.then(|| "the End before the Nether".into()),
            _ => self.away.map(|a| {
                let near = a.near.map_or(String::new(), |(x, z)| format!(" but for chunk {x:+} {z:+}"));
                format!("after tick {} for {}{near}", a.after, a.ticks)
            }),
        }
    }

    fn without(mut self, factor: &str) -> Condition {
        match factor {
            "turn" => self.turn.rotation = Rotation::None,
            "mirror" => self.turn.mirror = Mirror::None,
            "x" => self.shift.x = 0,
            "y" => self.shift.y = 0,
            "z" => self.shift.z = 0,
            "seed" => self.seed = 0,
            "start" => self.start = 0,
            "late" => self.late = None,
            "restart" => (self.restart, self.order) = (None, 0),
            "levels" => self.end_first = false,
            _ => (self.away, self.system) = (None, None),
        }
        self
    }

    /// Why the bench of the real game cannot try it, if it cannot. This alone decides it, for
    /// [`Axes::keep_for_game`] too.
    pub fn beyond_game(&self) -> Option<&'static str> {
        if self.away.is_some() {
            Some("the game's bench keeps every chunk loaded")
        } else if self.restart.is_some() {
            Some("the game's server cannot be restarted halfway")
        } else if self.end_first {
            Some("the game's server keeps the order of its dimensions until it starts again")
        } else if self.seed != 0 {
            Some("the game draws its own random numbers")
        } else {
            None
        }
    }

    /// What it changes, and to what.
    fn factors(&self) -> Vec<(&'static str, String)> {
        FACTORS.iter().filter_map(|f| Some((*f, self.value(f)?))).collect()
    }
}

impl fmt::Display for Condition {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let all: Vec<String> = self.factors().iter().map(|(k, v)| format!("{k} {v}")).collect();
        f.write_str(if all.is_empty() { "as it is".into() } else { all.join(", ") }.as_str())?;
        self.system.map_or(Ok(()), |s| f.write_str([" without Moonrise", " with Moonrise"][s as usize]))
    }
}

/// The values to try for each thing a condition changes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Axes {
    pub turns: Vec<Turn>,
    pub shifts: Vec<Pos>,
    pub seeds: Vec<u64>,
    pub starts: Vec<u32>,
    pub late: Vec<Late>,
    pub restarts: Vec<u32>,
    pub away: Vec<Away>,
    /// Orders of the dimensions, as [`Condition::end_first`].
    pub orders: Vec<bool>,
    /// Whole conditions to try besides, such as an unloading with a chunk border in the middle.
    pub also: Vec<Condition>,
}

/// How many restarts are tried unless told otherwise.
const RESTARTS: usize = 24;

/// What the plain run did, for [`Axes::usual`] to choose times by.
#[derive(Clone, Debug, Default)]
pub struct Course {
    /// The blocks each tick changed.
    pub changed: BTreeMap<u32, BTreeSet<Pos>>,
}

impl Course {
    fn of(plain: &Run) -> Course {
        let mut course = Course::default();
        for (tick, p, ..) in &plain.changes {
            course.changed.entry(*tick).or_default().insert(*p);
        }
        course
    }

    /// At most `n` ticks, each the one that changes the most blocks none before it did, so that
    /// what happens once in a long run is not lost among the beats of a clock.
    fn telling(&self, n: usize) -> Vec<u32> {
        let mut seen: BTreeSet<Pos> = BTreeSet::new();
        let mut out = Vec::new();
        while out.len() < n {
            let new = |c: &BTreeSet<Pos>| c.iter().filter(|p| !seen.contains(p)).count();
            let best = self.changed.iter().map(|(t, c)| (new(c), std::cmp::Reverse(*t))).max();
            let Some((1.., std::cmp::Reverse(t))) = best else { break };
            seen.extend(&self.changed[&t]);
            out.push(t);
        }
        out
    }
}

/// Whether an operation only lets time pass.
fn waits(op: &Op) -> bool {
    matches!(op, Op::Tick { .. } | Op::Until { .. })
}

/// How long a build is left alone. All periods the game's block entities go by but the beacon's
/// divide it, so that it changes nothing else.
const AWAY: u32 = 40;

/// Whether an operation puts a player in the world.
fn stays(op: &Op) -> bool {
    matches!(op, Op::Player { .. } | Op::Open { .. })
}

/// At most `n` of a list, evenly spread.
fn thin<T: Copy>(list: &[T], n: usize) -> Vec<T> {
    let n = n.min(list.len());
    (0..n).map(|i| list[i * list.len() / n]).collect()
}

impl Axes {
    /// Every way a build can face; each offset within a chunk along x and z, a few heights, the
    /// other side of zero on each axis and both, far away, and places where dust updates around
    /// itself in other orders; a few seeds; game times that meet the periods of 2, 4, 5, 8, 20 and
    /// 40 ticks at other points; each action up to two ticks early and four late; restarts around
    /// the ticks of `course` that changed blocks and spread over all of the plain run's `ticks`;
    /// the build left alone after a few of those; and restarts and unloadings with a chunk border
    /// through the middle of the build.
    ///
    /// A trial with all dimensions stays where it is but for its height, as portals join places
    /// that are eight times as far apart on one side; it is not left alone; and the Nether and the
    /// End also tick in the other order.
    pub fn usual(trial: &Trial, course: &Course, ticks: u32) -> Axes {
        let kind = trial.setup.dimension.kind();
        let (low, high) = (trial.setup.area.min.y, trial.setup.area.max.y);
        let fits = |p: &Pos| {
            let up = trial.setup.origin.y + p.y;
            low + up >= kind.min_y && high + up < kind.min_y + kind.height
        };
        let mut shifts: Vec<Pos> = (1..16).flat_map(|n| [Pos::new(n, 0, 0), Pos::new(0, 0, n)]).collect();
        shifts.extend([1, 2, 5, 8, 15].map(|n| Pos::new(0, n, 0)));
        // As far on the other side of zero, still at the same offset within a chunk.
        let far = |n: i32, size: i32| -(((2 * n + size).abs() / 16 + 2) * 16);
        let (o, size) = (trial.setup.origin + trial.setup.area.min, trial.setup.area.size());
        let (x, z) = (far(o.x, size.x), far(o.z, size.z));
        shifts.extend([Pos::new(x, 0, 0), Pos::new(0, 0, z), Pos::new(x, 0, z), Pos::new(1_000_000, 0, -1_000_000)]);
        // The order of a `HashSet` of the blocks around dust also hangs on the upper half of their
        // hashes, which only steps of hundreds of blocks change. With these, the orders met are
        // those of 97 in 100 places; with the shifts above alone, of 62.
        shifts.extend((1..=16).map(|k| Pos::new(11 * k, 0, 320 * k)));
        shifts.retain(fits);
        // Of the ways to say the same turn, the plainest.
        let mut ways: Vec<Turn> = Turn::all().collect();
        ways.sort_by_key(|t| (t.mirror != Mirror::None) as u8 + (t.rotation != Rotation::None) as u8);
        let mut turns: Vec<Turn> = Vec::new();
        for t in ways {
            let same = |o: &Turn| [Dir::North, Dir::East].iter().all(|d| o.dir(*d) == t.dir(*d));
            if !turns.iter().any(same) {
                turns.push(t);
            }
        }
        turns.remove(0);
        let acts = trial.ops.iter().enumerate().filter(|(_, op)| !waits(op));
        // Actions with no tick between them move together, so only the first of them is moved.
        let first = acts.filter(|(i, _)| *i > 0 && waits(&trial.ops[i - 1]));
        let late = first.flat_map(|(op, _)| [-2, -1, 1, 2, 3, 4].map(|by| Late { op, by })).collect();
        let around = |list: Vec<u32>| list.into_iter().flat_map(|t| [t.saturating_sub(1), t]).collect::<Vec<_>>();
        let run = |t: &u32| (1..ticks).contains(t);
        let telling = course.telling(RESTARTS / 3);
        let mut restarts: BTreeSet<u32> = around(telling.clone()).into_iter().filter(run).collect();
        let busy: BTreeSet<u32> = around(course.changed.keys().copied().collect()).into_iter().collect();
        for list in [busy.into_iter().filter(run).collect::<Vec<_>>(), (1..ticks).collect()] {
            let rest: Vec<u32> = list.into_iter().filter(|t| !restarts.contains(t)).collect();
            restarts.extend(thin(&rest, RESTARTS.saturating_sub(restarts.len())));
        }
        let restarts: Vec<u32> = restarts.into_iter().collect();
        // Wherever a player is, chunks are loaded.
        let has_player = trial.ops.iter().any(stays);
        // Unloaded, and at each edge of what a player keeps loaded, one chunk at a time.
        let chunks = chunks_of(&trial.setup);
        let wide = chunks[chunks.len() - 1].0 - chunks[0].0 + 1;
        let near = [None, Some((-1, 0)), Some((-2, 0)), Some((wide, 0)), Some((wide + 1, 0))];
        let mut leave = thin(&restarts, 3);
        leave.insert(0, 0);
        let levels = trial.setup.levels;
        if levels {
            turns.clear();
            shifts.retain(|p| (p.x, p.z) == (0, 0));
        }
        let away = |after| near.map(|near| Away { after, ticks: AWAY, near });
        let away = if has_player || levels { Vec::new() } else { leave.into_iter().flat_map(away).collect() };

        let mut also: Vec<Condition> = Vec::new();
        // While half of the build stands still, the other half goes on.
        let mut middle: Vec<u32> = telling.into_iter().filter(run).take(3).collect();
        if middle.is_empty() {
            middle = thin(&restarts, 3);
        }
        for (along, middle_of) in [(Pos::new(1, 0, 0), o.x + size.x / 2), (Pos::new(0, 0, 1), o.z + size.z / 2)] {
            let by = -middle_of.rem_euclid(16);
            let shift = Pos::new(along.x * by, 0, along.z * by);
            let chunks = chunks_of(&Setup { origin: trial.setup.origin + shift, ..trial.setup.clone() });
            let (a, b) = (chunks[0], chunks[chunks.len() - 1]);
            let wide = if along.x == 1 { b.0 - a.0 } else { b.1 - a.1 } + 1;
            for &after in &middle {
                let c = Condition { shift, ..Condition::default() };
                also.extend([0, 1].map(|order| Condition { restart: Some(after), order, ..c }));
                if !has_player {
                    also.extend([-1, -2, wide, wide + 1].map(|n| {
                        let near = Some((along.x * n, along.z * n));
                        Condition { away: Some(Away { after, ticks: AWAY, near }), ..c }
                    }));
                }
            }
        }
        if levels {
            also.clear();
        }
        Axes {
            turns,
            shifts,
            seeds: vec![1, 2, 3, 4],
            starts: vec![1, 2, 3, 4, 5, 6, 7, 10, 20, 40],
            late,
            restarts,
            away,
            orders: if levels { vec![true] } else { Vec::new() },
            also,
        }
    }

    /// Each value alone, by what it changes, and then the conditions given whole.
    fn singles(&self) -> [Vec<Condition>; 9] {
        let c = Condition::default();
        [
            self.turns.iter().map(|&turn| Condition { turn, ..c }).collect(),
            self.shifts.iter().map(|&shift| Condition { shift, ..c }).collect(),
            self.seeds.iter().map(|&seed| Condition { seed, ..c }).collect(),
            self.starts.iter().map(|&start| Condition { start, ..c }).collect(),
            self.late.iter().map(|&l| Condition { late: Some(l), ..c }).collect(),
            self.restarts.iter().map(|&t| Condition { restart: Some(t), ..c }).collect(),
            self.away.iter().map(|&a| Condition { away: Some(a), ..c }).collect(),
            self.orders.iter().map(|&end_first| Condition { end_first, ..c }).collect(),
            self.also.clone(),
        ]
    }

    /// Leaves the build alone after each of the ticks `after`, for each of `ticks`, in place of the
    /// usual ones if given, with the same chunks unloaded.
    pub fn leave(&mut self, after: Option<&[u32]>, ticks: Option<&[u32]>) {
        let whole = |a: &Away| Condition { away: Some(*a), ..Condition::default() };
        let old: Vec<Condition> = self.away.iter().map(whole).chain(self.also.iter().copied()).collect();
        let of = |c: &Condition, n: u32, ticks: u32| {
            c.away.map(|a| Condition { away: Some(Away { after: n, ticks, ..a }), ..*c })
        };
        let ticks = ticks.unwrap_or(&[AWAY]);
        let mut seen: HashSet<Condition> = HashSet::new();
        let mut new: Vec<Condition> = Vec::new();
        for c in &old {
            let Some(usual) = c.away else { continue };
            for &n in after.unwrap_or(&[usual.after]) {
                new.extend(ticks.iter().filter_map(|&t| of(c, n, t)).filter(|c| seen.insert(*c)));
            }
        }
        let (alone, moved): (Vec<_>, Vec<_>) = new.into_iter().partition(|c| c.factors().len() == 1);
        self.away = alone.iter().filter_map(|c| c.away).collect();
        self.also.retain(|c| c.away.is_none());
        self.also.extend(moved);
    }

    /// Leaves out what the real game cannot try, and tells how many values that were, by the
    /// reason.
    pub fn keep_for_game(&mut self) -> BTreeMap<&'static str, usize> {
        let mut out = BTreeMap::new();
        let c = Condition::default();
        let mut stays = |c: Condition| match c.beyond_game() {
            Some(why) => {
                *out.entry(why).or_default() += 1;
                false
            }
            None => true,
        };
        self.seeds.retain(|&seed| stays(Condition { seed, ..c }));
        self.restarts.retain(|&t| stays(Condition { restart: Some(t), ..c }));
        self.away.retain(|&a| stays(Condition { away: Some(a), ..c }));
        self.orders.retain(|&end_first| stays(Condition { end_first, ..c }));
        self.also.retain(|&c| stays(c));
        out
    }

    /// How many combinations there are, the plain one included.
    fn combinations(&self) -> usize {
        let lens = [
            self.turns.len(),
            self.shifts.len(),
            self.seeds.len(),
            self.starts.len(),
            self.late.len(),
            self.restarts.len(),
            self.away.len(),
            self.orders.len(),
        ];
        lens.into_iter().fold(1, |a: usize, n| a.saturating_mul(n + 1))
    }

    /// The `n`th combination, the plain one being 0.
    fn combination(&self, mut n: usize) -> Condition {
        fn pick<T: Copy>(n: &mut usize, list: &[T]) -> Option<T> {
            let i = *n % (list.len() + 1);
            *n /= list.len() + 1;
            (i > 0).then(|| list[i - 1])
        }
        Condition {
            turn: pick(&mut n, &self.turns).unwrap_or_default(),
            shift: pick(&mut n, &self.shifts).unwrap_or(Pos::ZERO),
            seed: pick(&mut n, &self.seeds).unwrap_or_default(),
            start: pick(&mut n, &self.starts).unwrap_or_default(),
            late: pick(&mut n, &self.late),
            restart: pick(&mut n, &self.restarts),
            away: pick(&mut n, &self.away),
            end_first: pick(&mut n, &self.orders).unwrap_or_default(),
            ..Condition::default()
        }
    }

    /// Every combination, and what is given whole, if there are at most `limit`. Otherwise each
    /// value alone and what is given whole, then combinations drawn from all of them. If even the
    /// first are too many, what has the most values gives way first, down to an equal share.
    pub fn conditions(&self, limit: usize) -> Vec<Condition> {
        let total = self.combinations();
        if (total - 1).saturating_add(self.also.len()) <= limit {
            return (1..total).map(|n| self.combination(n)).chain(self.also.iter().copied()).collect();
        }
        let mut singles = self.singles();
        singles.sort_by_key(Vec::len);
        // Some room is left for combinations.
        let most = limit - limit / 10;
        let mut out: Vec<Condition> = Vec::new();
        for (i, list) in singles.iter().enumerate() {
            out.extend(thin(list, (most - out.len()) / (singles.len() - i)));
        }
        let mut seen: BTreeSet<usize> = BTreeSet::new();
        let mut state = 0u64;
        let mut tries = 0;
        while out.len() < limit && tries < 20 * limit {
            tries += 1;
            // SplitMix64: the same draw every time.
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut x = (state ^ (state >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            let n = ((x ^ (x >> 31)) % total as u64) as usize;
            let c = self.combination(n);
            if c.factors().len() > 1 && seen.insert(n) {
                out.push(c);
            }
        }
        out
    }
}

/// How much to try.
#[derive(Clone)]
pub struct Options {
    /// [`Axes::usual`] if none.
    pub axes: Option<Axes>,
    pub limit: usize,
    /// Threads; as many as the machine has if 0.
    pub threads: usize,
    pub stop: Option<Arc<AtomicBool>>,
}

impl Options {
    fn stopped(&self) -> bool {
        self.stop.as_ref().is_some_and(|s| s.load(Ordering::Relaxed))
    }
}

impl Default for Options {
    fn default() -> Options {
        Options { axes: None, limit: 200, threads: 0, stop: None }
    }
}

/// Where a run first leaves the plain one, in the trial's positions, facing and ticks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Parting {
    pub tick: u32,
    pub at: Pos,
    pub expected: String,
    pub got: String,
    /// How many other blocks differ after that tick.
    pub others: usize,
    /// Where the block is in the world of that run.
    pub placed: Pos,
    /// Whether the blocks are the same again at the end.
    pub meets_again: bool,
}

impl fmt::Display for Parting {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let others = if self.others == 0 { String::new() } else { format!(" and {} more", self.others) };
        let end = if self.meets_again { "; the same at the end" } else { "" };
        write!(f, "tick {}: {} is {}, not {}{others}{end}", self.tick, self.at, self.got, self.expected)
    }
}

/// What came of one condition.
#[derive(Clone, Debug, Serialize)]
pub struct Outcome {
    pub condition: Condition,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parting: Option<Parting>,
    /// Checks that do not hold and operations that went another way.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub wrong: Vec<String>,
    /// Containers and entities that differ at the end.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<String>,
    /// What is known of how it came to that, where it is not fine.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub why: Vec<String>,
}

impl Outcome {
    /// Whether the end is another than the plain run's.
    fn lasts(&self) -> bool {
        !self.wrong.is_empty() || !self.left.is_empty() || self.parting.as_ref().is_some_and(|p| !p.meets_again)
    }
}

/// Conditions that break the machine in one way: what they change, and which values did.
#[derive(Clone, Debug, Serialize)]
pub struct Break {
    /// Such as `restart` or `turn + z`.
    pub change: String,
    /// For an unloading, whose code it breaks with; the values that break with one system alone are
    /// told apart from those that break with both.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub systems: Vec<ChunkSystem>,
    pub values: Vec<String>,
    /// How many values of it were tried alone; 0 for more than one change at once.
    pub tried: usize,
    /// How many of `values` leave something else at the end; the others only get there otherwise,
    /// such as a tick later.
    pub lasting: usize,
    /// What such a change does in the game that a machine can depend on.
    pub means: String,
    /// The one that leaves the plain run first, of those that end differently if any does.
    pub example: Outcome,
}

/// What [`check`] found.
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    /// Whether every condition was fine.
    pub ok: bool,
    /// The plain run; nothing else is tried if it fails.
    pub plain: Outcome,
    /// Whose code unloads chunks in a game with the profile's mods.
    pub system: ChunkSystem,
    /// Ticks the plain run took.
    pub ticks: u32,
    pub tried: usize,
    /// How many were to be tried: more than `tried` if [`Options::stop`] was set on the way.
    pub asked: usize,
    /// Of each kind of change, how many values were tried alone and how many there are.
    pub kinds: Vec<(Kind, usize, usize)>,
    /// After which ticks the build was left alone and for how many.
    pub leaves: BTreeSet<(u32, u32)>,
    /// How many conditions to ask for so that each value is tried alone.
    pub enough: usize,
    pub failed: usize,
    pub breaks: Vec<Break>,
    /// Conditions that are fine by the checks though the run was not the same.
    pub parted: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// A place and, in another dimension than the run ended in, that dimension.
type Spot = (Pos, String);

/// What a run left, turned back.
struct Run {
    /// Ordered by tick.
    changes: Vec<(u32, Pos, String, String)>,
    /// Which operations failed, and why.
    failed: Vec<Option<String>>,
    /// The tick each operation began at.
    began: Vec<u32>,
    wrong: Vec<String>,
    boxes: BTreeMap<Spot, Vec<String>>,
    entities: BTreeMap<String, u32>,
    ticks: u32,
    notes: Vec<String>,
    /// What a restart lost.
    lost: Forgotten,
    /// The containers that are still being filled or emptied at the end.
    unsettled: BTreeSet<Spot>,
}

/// Changes the places in the world that what is in `v` remembers.
fn move_places(v: &mut Volume, to: &impl Fn(Pos) -> Pos) {
    let entities = v.entities.iter_mut().filter_map(|e| e.nbt.as_mut());
    entities.chain(v.block_entities.values_mut()).for_each(|tag| transform::move_places(tag, to));
}

/// Turns states given as text, keeping a block entity's tag after them.
fn turned_text(turn: Turn, state: &str) -> Result<String> {
    let (block, tag) = state.split_at(state.find('{').unwrap_or(state.len()));
    // A tag of blocks has no direction in its name.
    if block.starts_with('#') {
        return Ok(state.to_string());
    }
    Ok(format!("{}{tag}", turn.state(&BlockState::parse(block)?)))
}

impl Check {
    /// The same question about a build put elsewhere.
    pub fn placed(&self, to: &Placement) -> Result<Check> {
        let state = |s: &Option<String>| s.as_ref().map(|s| turned_text(to.turn, s)).transpose();
        let each = |l: &[Check]| l.iter().map(|c| c.placed(to)).collect::<Result<Vec<_>>>();
        Ok(Check {
            at: self.at.map(|p| to.pos(p)),
            is: state(&self.is)?,
            not: state(&self.not)?,
            area: self.area.map(|a| to.area_of(a)),
            feet: self.feet.map(|y| to.point([0.0, y, 0.0])[1]),
            all: each(&self.all)?,
            any: each(&self.any)?,
            ..self.clone()
        })
    }
}

impl Op {
    /// The same done to a build put elsewhere. A command is only repeated, so one that names a
    /// place is refused.
    pub fn placed(&self, to: &Placement, data: &GameData) -> Result<Op> {
        let state = |s: &str| turned_text(to.turn, s);
        let mut op = self.clone();
        match &mut op {
            Op::Set { at, state: s, .. } | Op::Place { at, state: s } => (*at, *s) = (to.pos(*at), state(s)?),
            Op::Fill { from, to: end, state: s, only, .. } => {
                (*from, *end, *s) = (to.pos(*from), to.pos(*end), state(s)?);
                *only = only.as_ref().map(|o| state(o)).transpose()?;
            }
            Op::Build { at, legend, layers, .. } => {
                for s in legend.values_mut() {
                    *s = state(s)?;
                }
                let Some(area) = crate::bounds([self]) else { return Ok(op) };
                let new = to.area_of(area);
                let size = new.size();
                let mut grid = vec![vec![vec!['.'; size.x as usize]; size.z as usize]; size.y as usize];
                for (y, rows) in layers.iter().enumerate() {
                    for (z, row) in rows.iter().enumerate() {
                        for (x, c) in row.chars().enumerate() {
                            let p = to.pos(*at + Pos::new(x as i32, y as i32, z as i32)) - new.min;
                            grid[p.y as usize][p.z as usize][p.x as usize] = c;
                        }
                    }
                }
                *layers = grid.iter().map(|l| l.iter().map(|r| r.iter().collect()).collect()).collect();
                *at = new.min;
            }
            Op::Use { at, face, .. } => (*at, *face) = (to.pos(*at), face.map(|f| to.turn.dir(f))),
            Op::Mine { at, .. } | Op::Insert { at, .. } | Op::Take { at, .. } | Op::Open { at } | Op::Close { at } => {
                *at = to.pos(*at)
            }
            Op::Summon { entity, pos, nbt } => {
                let tag = nbt.as_deref().map(from_snbt).transpose()?;
                let e = to.entity(&Entity { id: entity.clone(), pos: *pos, uuid: None, nbt: tag }, Style::Exact);
                (*pos, *nbt) = (e.pos, e.nbt.as_ref().map(to_snbt));
            }
            Op::Remove { area } | Op::Interact { area, .. } | Op::Attack { area, .. } => *area = to.area_of(*area),
            Op::Player { pos, .. } => *pos = to.point(*pos),
            Op::Command { cmd } => {
                if names_a_place(cmd) {
                    bail!("`{cmd}` names a place, which cannot be moved with the build: use another operation");
                }
            }
            Op::Tick { .. } | Op::Enter(_) => {}
            Op::Until { check, .. } => *check = check.placed(to)?,
            Op::Paste(v) => *v = Arc::new(to.volume(data, v, Style::Exact)?),
        }
        Ok(op)
    }
}

/// Whether a command holds three coordinates in a row, or a selector that does.
fn names_a_place(cmd: &str) -> bool {
    let coordinate = |w: &str| {
        let rest = w.trim_start_matches(['~', '^']);
        rest.len() < w.len() && rest.is_empty() || rest.parse::<f64>().is_ok()
    };
    let words: Vec<bool> = cmd.split_whitespace().map(coordinate).collect();
    let selects =
        cmd.split(['[', ',']).any(|p| ["x=", "y=", "z=", "dx=", "dy=", "dz="].iter().any(|k| p.trim().starts_with(k)));
    words.windows(3).any(|w| w.iter().all(|c| *c)) || selects
}

/// Follows a run tick by tick, restarting the server when it is time.
struct Clock<'w, 'a> {
    w: &'w mut World<'a>,
    now: u32,
    restart: Option<u32>,
    /// See [`Condition::order`].
    order: u64,
    lost: Forgotten,
    away: Option<Away>,
    /// How far this run is behind the plain one.
    behind: i32,
    /// The chunks of the build.
    chunks: Vec<(i32, i32)>,
}

impl Clock<'_, '_> {
    /// Never between an action and the tick after it: the game handles what players do at the head
    /// of a tick (`MinecraftServer.processPacketsAndTick`) and saves after one.
    fn restart_if_due(&mut self) -> Result<()> {
        if self.restart.is_some_and(|t| t <= self.now) {
            self.restart = None;
            let sim = self.w.simulator_mut().context("the real game's server cannot be restarted halfway")?;
            // The game draws new random numbers from here on, which is what `seed` is for.
            self.lost = sim.restart(&Restart { order: self.order, ..Restart::default() });
        }
        Ok(())
    }

    fn leave_if_due(&mut self) -> Result<()> {
        let Some(a) = self.away.filter(|a| a.after <= self.now.saturating_add_signed(-self.behind)) else {
            return Ok(());
        };
        self.away = None;
        let low = self.chunks[0];
        let near = a.near.map(|(x, z)| (low.0 + x, low.1 + z));
        self.force(false)?;
        let sim = self.w.simulator_mut().context("the real game's bench keeps every chunk loaded")?;
        near.inspect(|c| _ = sim.set_chunk_forced(*c, true));
        self.pass(a.ticks)?;
        self.behind += a.ticks as i32;
        let sim = self.w.simulator_mut().context("the simulator is gone")?;
        near.inspect(|c| _ = sim.set_chunk_forced(*c, false));
        self.force(true)
    }

    fn force(&mut self, on: bool) -> Result<()> {
        let sim = self.w.simulator_mut().context("the real game's bench keeps every chunk loaded")?;
        for &c in &self.chunks {
            sim.set_chunk_forced(c, on);
        }
        Ok(())
    }

    fn pass(&mut self, n: u32) -> Result<()> {
        let mut left = n;
        while left > 0 {
            let next = self.restart.map_or(left, |t| (t.saturating_sub(self.now)).clamp(1, left));
            self.w.tick(next)?;
            self.now += next;
            left -= next;
            self.restart_if_due()?;
        }
        Ok(())
    }

    /// Runs `n` ticks of the trial's own.
    fn tick(&mut self, n: u32) -> Result<()> {
        for _ in 0..n {
            self.pass(1)?;
            self.leave_if_due()?;
        }
        Ok(())
    }
}

/// Moves the action `late` tells and what follows it. An action can only come earlier than it did
/// if ticks run just before it.
fn moved(ops: &[Op], late: Late) -> Result<Vec<Op>> {
    let mut ops = ops.to_vec();
    if late.op >= ops.len() {
        bail!("there is no operation {} to move", late.op);
    }
    match late.by {
        0 => {}
        by @ 1.. => ops.insert(late.op, Op::Tick { n: by as u32 }),
        by => match late.op.checked_sub(1).map(|i| &mut ops[i]) {
            Some(Op::Tick { n }) if *n >= by.unsigned_abs() => *n -= by.unsigned_abs(),
            _ => bail!("operation {} cannot be {} ticks earlier", late.op, -by),
        },
    }
    Ok(ops)
}

/// Whether a condition can be tried at all: an action cannot come before the one it follows.
fn possible(trial: &Trial, c: &Condition) -> bool {
    c.late.is_none_or(|l| moved(&trial.ops, l).is_ok())
}

fn run(w: &mut World, trial: &Trial, c: &Condition) -> Result<Run> {
    let place = Placement::new(trial.setup.area, c.turn, trial.setup.area.min);
    let mut setup = trial.setup.clone();
    setup.area = place.area();
    setup.origin = setup.origin + c.shift;
    // The empty world runs the ticks before, and the clock ends where the trial's starts.
    setup.clock -= c.start as i64;
    let chunks = chunks_of(&setup);
    setup.end_first |= c.end_first;
    if c.away.is_some() {
        if setup.levels {
            bail!("a build in several dimensions cannot be left alone");
        }
        // The game saves what is marked at once, and Moonrise in five minutes: this is a machine that
        // has stood for longer.
        let autosave_in = match c.system.unwrap_or_else(|| ChunkSystem::of(w.data())) {
            ChunkSystem::Vanilla => ChunkRules::default().autosave_in,
            ChunkSystem::Moonrise => 1,
        };
        setup.chunks =
            Some(ChunkRules { forced: chunks.clone(), system: c.system, autosave_in, ..ChunkRules::default() });
    }
    w.reset(&setup)?;
    w.tick(c.start)?;
    let data = w.data().clone();
    if let Some(v) = &trial.build {
        let mut v = place.volume(&data, v, Style::Exact)?;
        let (area, o) = (place.area(), setup.origin);
        move_places(&mut v, &|p| if area.contains(p) { p + o } else { p });
        let missing = w.paste(&v)?;
        if !missing.is_empty() {
            bail!("entities of the build cannot be made: {}", missing.join("; "));
        }
    }
    let expects = trial.expects.iter().map(|e| e.placed(&place)).collect::<Result<Vec<_>>>()?;
    let mut vigil = Vigil::new(w, &expects)?;
    let ops = c.late.map_or(Ok(trial.ops.clone()), |l| moved(&trial.ops, l))?;
    let mut clock = Clock {
        w,
        now: 0,
        restart: c.restart,
        order: c.order,
        lost: Forgotten::default(),
        away: c.away,
        behind: 0,
        chunks,
    };
    clock.restart_if_due()?;
    clock.leave_if_due()?;
    let (mut failed, mut began, mut wrong) = (Vec::new(), Vec::new(), Vec::new());
    for (i, op) in ops.iter().enumerate() {
        began.push(clock.now);
        let done = match op.placed(&place, &data)? {
            // The wait put in is no tick of the trial's.
            Op::Tick { n } if c.late.is_some_and(|l| l.by > 0 && l.op == i) => {
                clock.pass(n)?;
                clock.behind += n as i32;
                None
            }
            Op::Tick { n } => {
                clock.tick(n)?;
                None
            }
            Op::Until { check, max } => {
                let watch = check.watch(clock.w)?;
                let mut left = max;
                loop {
                    if watch.holds(clock.w)? {
                        break None;
                    }
                    if left == 0 {
                        let why = format!("not within {max} ticks: {}", watch.found(clock.w)?);
                        wrong.push(why.clone());
                        break Some(why);
                    }
                    clock.tick(1)?;
                    left -= 1;
                }
            }
            op => {
                let done = clock.w.run(&op)?;
                done.failed.then(|| done.said.unwrap_or_default())
            }
        };
        failed.push(done);
        if c.late.is_some_and(|l| l.by < 0 && l.op == i + 1) {
            clock.behind += c.late.map_or(0, |l| l.by);
        }
    }
    if let Some(l) = c.late.filter(|l| l.by > 0) {
        // The wait put in is no operation of the trial.
        failed.remove(l.op);
        began.remove(l.op);
    }
    let ended = clock.now;
    while vigil.look(clock.w, clock.now - ended)? {
        clock.tick(1)?;
    }
    for (i, s) in vigil.stands.iter().enumerate() {
        if let Stand::Failed(why) = s {
            wrong.push(format!("expect[{i}] {why}"));
        }
    }
    let (ticks, mut lost) = (clock.now, clock.lost);
    for p in [&mut lost.block_events, &mut lost.moving, &mut lost.torches].into_iter().flatten() {
        *p = place.back(*p - setup.origin);
    }
    for check in &trial.checks {
        let watch = check.placed(&place)?.watch(w)?;
        if !watch.holds(w)? {
            wrong.push(watch.found(w)?);
        }
    }

    let mut back = Back { turn: inverse(c.turn), names: HashMap::new() };
    let mut changes = Vec::new();
    for Event(tick, _, x, y, z, from, to) in w.changes()? {
        // The empty world changes nothing.
        let tick = (tick as u32).saturating_sub(c.start);
        changes.push((tick, place.back(Pos::new(x, y, z)), back.state(&from)?, back.state(&to)?));
    }
    let ends = ends_of(w, setup.area)?;
    let boxes = boxes_of(&ends, &place);
    let mut entities = BTreeMap::new();
    for (e, where_) in ends.iter().flat_map(|(d, v)| v.entities.iter().map(move |e| (e, d))) {
        let at = |p: [f64; 3]| Pos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32);
        if !wanted(trial, place.back(at(e.pos))) {
            continue;
        }
        let item = e.nbt.as_ref().filter(|_| short(&e.id) == "item");
        let id = item.and_then(|n| crate::text(rdk_core::nbt::path(n, &["Item", "id"]))).map(short);
        let count = item.and_then(|n| crate::number(rdk_core::nbt::path(n, &["Item", "count"]))).unwrap_or(1.0);
        *entities.entry(id.map_or(short(&e.id), |i| format!("item {i}")) + where_).or_default() += count as u32;
    }
    Ok(Run {
        changes,
        failed,
        began,
        wrong,
        boxes,
        entities,
        ticks,
        notes: w.take_notes(),
        lost,
        unsettled: BTreeSet::new(),
    })
}

/// What `area` holds in each dimension there is, the one the run ended in first; the others go by
/// a text that names them.
fn ends_of(w: &mut World, area: Area) -> Result<Vec<(String, Volume)>> {
    let mut ends = vec![(String::new(), w.volume(area)?)];
    if let Some(here) = w.simulator().map(|s| s.dimension()).filter(|_| w.dimensions().len() > 1) {
        for d in w.dimensions().to_vec().into_iter().filter(|d| *d != here) {
            w.go(d)?;
            ends.push((format!(" in {}", d.id()), w.volume(area)?));
        }
        w.go(here)?;
    }
    Ok(ends)
}

/// What each container of a build holds.
fn boxes_of(ends: &[(String, Volume)], place: &Placement) -> BTreeMap<Spot, Vec<String>> {
    let mut boxes = BTreeMap::new();
    for (p, tag, where_) in ends.iter().flat_map(|(d, v)| v.block_entities.iter().map(move |(p, t)| (p, t, d))) {
        let slots = slots_of(tag);
        if !slots.is_empty() {
            let one = |s: &crate::Slot| format!("{} {}{}", s.count, s.item, s.components.as_deref().unwrap_or(""));
            let held = slots.iter().map(|s| format!("{}: {}", s.slot, one(s))).collect();
            boxes.insert((place.back(*p), where_.clone()), held);
        }
    }
    boxes
}

/// The chunks a trial's area reaches, the lowest first.
fn chunks_of(setup: &Setup) -> Vec<(i32, i32)> {
    let (lo, hi) = (setup.area.min + setup.origin, setup.area.max + setup.origin);
    (lo.x >> 4..=hi.x >> 4).flat_map(|x| (lo.z >> 4..=hi.z >> 4).map(move |z| (x, z))).collect()
}

/// The turn that takes `t` back, for states.
fn inverse(t: Turn) -> Turn {
    let undoes = |i: &Turn| [Dir::North, Dir::East].iter().all(|d| i.dir(t.dir(*d)) == *d);
    Turn::all().find(undoes).expect("every turn has an inverse")
}

/// States turned back, by name.
struct Back {
    turn: Turn,
    names: HashMap<String, String>,
}

impl Back {
    fn state(&mut self, name: &str) -> Result<String> {
        if self.turn == Turn::NONE {
            return Ok(name.to_string());
        }
        if let Some(s) = self.names.get(name) {
            return Ok(s.clone());
        }
        let s = self.turn.state(&BlockState::parse(name)?).to_string();
        self.names.insert(name.to_string(), s.clone());
        Ok(s)
    }
}

fn wanted(trial: &Trial, p: Pos) -> bool {
    trial.same_in.is_empty() || trial.same_in.iter().any(|a| a.contains(p))
}

/// The state each block that changes is left in by the ticks that change it.
type Steps<'a> = HashMap<Pos, Vec<(u32, &'a str)>>;

fn steps<'a>(trial: &Trial, run: &'a Run) -> Steps<'a> {
    let mut all: HashMap<Pos, (&str, Vec<(u32, &str)>)> = HashMap::new();
    for (tick, p, from, to) in run.changes.iter().filter(|c| wanted(trial, c.1)) {
        let (_, list) = all.entry(*p).or_insert((from, Vec::new()));
        match list.last_mut() {
            Some(last) if last.0 == *tick => last.1 = to,
            _ => list.push((*tick, to)),
        }
    }
    let settled = |(p, (first, list)): (Pos, (&'a str, Vec<(u32, &'a str)>))| {
        let mut now = first;
        // What is as it was after the tick has not changed.
        let list: Vec<_> = list.into_iter().filter(|(_, s)| std::mem::replace(&mut now, s) != *s).collect();
        (p, list)
    };
    all.into_iter().map(settled).filter(|(_, l)| !l.is_empty()).collect()
}

/// The blocks that do as in the plain run by its own clock, though an action comes at another
/// time: what the action has nothing to do with, such as a clock beside it.
fn untouched(plain: &Steps, new: &Steps, until: u32) -> HashSet<Pos> {
    let upto = |l: Option<&Vec<(u32, &str)>>| -> Vec<(u32, String)> {
        l.into_iter().flatten().filter(|s| s.0 <= until).map(|(t, s)| (*t, s.to_string())).collect()
    };
    plain.keys().filter(|p| upto(plain.get(p)) == upto(new.get(p))).copied().collect()
}

/// How many times a block changes after the last action before it is taken to never rest.
const BEATS: usize = 3;

/// The blocks that go on changing to the end after tick `since`, with the states they take and the
/// longest time between two changes.
fn beats<'a>(steps: &Steps<'a>, since: u32, end: u32) -> HashMap<Pos, (BTreeSet<&'a str>, u32)> {
    let beat = |(p, list): (&Pos, &Vec<(u32, &'a str)>)| {
        let late: Vec<_> = list.iter().filter(|s| s.0 > since).collect();
        let pause = late.windows(2).map(|w| w[1].0 - w[0].0).max()?;
        let alive = late.len() >= BEATS && end - late[late.len() - 1].0 <= pause + 2;
        alive.then(|| (*p, (late.iter().map(|s| s.1).collect(), pause)))
    };
    steps.iter().filter_map(beat).collect()
}

/// The tick after which nothing is done any more.
fn last_act(trial: &Trial, plain: &Run) -> u32 {
    trial.ops.iter().zip(&plain.began).filter(|(op, _)| !waits(op)).map(|(_, t)| *t).max().unwrap_or(0)
}

/// The blocks that never rest in either run and take the same states: an unloading leaves a clock
/// at another beat, which is no fault.
fn beating(trial: &Trial, plain: (&Run, &Steps), new: (&Run, &Steps), away: Away) -> HashSet<Pos> {
    let since = last_act(trial, plain.0);
    let old = beats(plain.1, since, plain.0.ticks);
    let now = beats(new.1, since + if away.after <= since { away.ticks } else { 0 }, new.0.ticks);
    let alike = |(p, (states, pause)): (Pos, (BTreeSet<&str>, u32))| {
        let (others, longest) = now.get(&p)?;
        // Its rest while it was left alone is no beat of its own.
        let same = states == *others && new.0.ticks - new.1[&p].last()?.0 <= pause + 2;
        (same && *longest <= pause + away.ticks + 2).then_some(p)
    };
    old.into_iter().filter_map(alike).collect()
}

/// The most ticks a run may be ahead or behind to be told as such.
const DRIFT: i32 = 8;

/// The least and the most ticks the changes of `new` come after those of `plain`, if every block
/// goes through the same states in both.
fn drift(plain: &Run, new: &Run, a: &Steps, b: &Steps, c: &Condition, began: u32) -> Option<(i32, i32)> {
    let by = c.late.map_or(0, |l| l.by);
    let own = |t: u32| if t >= began.saturating_add_signed(by.min(0)) { t as i32 - by } else { t as i32 };
    let (mut least, mut most) = (0, 0);
    let none = Vec::new();
    for p in a.keys().chain(b.keys().filter(|p| !a.contains_key(p))) {
        let (x, y) = (a.get(p).unwrap_or(&none), b.get(p).unwrap_or(&none));
        for (s, t) in x.iter().zip(y) {
            let d = own(t.0) - s.0 as i32;
            if s.1 != t.1 || d.abs() > DRIFT {
                return None;
            }
            (least, most) = (least.min(d), most.max(d));
        }
        // What one run has no time left for.
        let cut = |l: &[(u32, &str)], n: usize, end: u32| l[n..].iter().all(|s| end as i32 - s.0 as i32 <= DRIFT);
        let n = x.len().min(y.len());
        if !cut(x, n, plain.ticks) || !cut(y, n, new.ticks) {
            return None;
        }
    }
    Some((least, most))
}

/// Where `new` first leaves `plain`, but for the blocks in `skip`.
fn parting(trial: &Trial, plain: &Run, new: &Run, c: &Condition, skip: &HashSet<Pos>) -> Option<Parting> {
    // Each tick of the plain run with the tick of the other to hold it against.
    let split = c.late.map_or((u32::MAX, 0), |l| (plain.began[l.op], l.by));
    let gone = c.away.map_or((u32::MAX, 0), |a| (a.after, a.ticks as i32));
    let other = |t: u32| {
        let by = [split, gone].iter().filter(|s| t >= s.0).map(|s| s.1).sum();
        t.saturating_add_signed(by)
    };
    let last = plain.ticks.max(new.ticks.saturating_add_signed(-split.1 - gone.1));
    let mut now: BTreeMap<Pos, [&str; 2]> = BTreeMap::new();
    let mut differ: BTreeSet<Pos> = BTreeSet::new();
    let mut next = [0, 0];
    let mut first: Option<Parting> = None;
    for tick in 0..=last {
        // The ticks an action that comes earlier leaves out have nothing to be held against.
        let out = split.1 < 0 && tick < split.0 && tick >= split.0.saturating_add_signed(split.1);
        for (side, (run, until)) in [(plain, Some(tick)), (new, (!out).then(|| other(tick)))].into_iter().enumerate() {
            while let Some((_, p, from, to)) = run.changes.get(next[side]).filter(|e| Some(e.0) <= until) {
                next[side] += 1;
                if !wanted(trial, *p) || skip.contains(p) {
                    continue;
                }
                let state = now.entry(*p).or_insert([from, from]);
                state[side] = to;
                if state[0] == state[1] {
                    differ.remove(p)
                } else {
                    differ.insert(*p)
                };
            }
        }
        if first.is_none()
            && !out
            && let Some(&at) = differ.first()
        {
            let place = Placement::new(trial.setup.area, c.turn, trial.setup.area.min);
            first = Some(Parting {
                tick,
                at,
                expected: now[&at][0].to_string(),
                got: now[&at][1].to_string(),
                others: differ.len() - 1,
                placed: place.pos(at) + trial.setup.origin + c.shift,
                meets_again: false,
            });
        }
    }
    if let Some(p) = &mut first {
        p.meets_again = differ.is_empty();
    }
    first
}

/// How many of each item some containers hold.
fn total<'a>(boxes: &'a BTreeMap<Spot, Vec<String>>, of: &BTreeSet<Spot>) -> BTreeMap<&'a str, u32> {
    let mut all = BTreeMap::new();
    for slot in boxes.iter().filter(|(p, _)| of.contains(p)).flat_map(|(_, l)| l) {
        let stack = slot.split_once(": ").and_then(|(_, s)| s.split_once(' '));
        if let Some((n, item)) = stack {
            *all.entry(item).or_default() += n.parse::<u32>().unwrap_or(0);
        }
    }
    all
}

/// `a` are the steps of `plain`.
fn judge(trial: &Trial, plain: &Run, a: &Steps, new: Run, condition: Condition) -> Outcome {
    let c = &condition;
    let b = steps(trial, &new);
    let mut skip = HashSet::new();
    if c.late.is_some() && c.away.is_none() {
        skip = untouched(a, &b, plain.ticks.min(new.ticks));
    }
    if let Some(away) = c.away {
        skip.extend(beating(trial, (plain, a), (&new, &b), away));
    }
    let parting = parting(trial, plain, &new, c, &skip).filter(|p| c.away.is_none() || !p.meets_again);
    // With the clock moved, items that never rest are met on another part of their way.
    let moving = (c.late.is_some() || c.away.is_some())
        && total(&plain.boxes, &plain.unsettled) == total(&new.boxes, &plain.unsettled);
    let mut left = Vec::new();
    let spots: BTreeSet<_> = plain.boxes.keys().chain(new.boxes.keys()).filter(|(p, _)| wanted(trial, *p)).collect();
    let list = |b: Option<&Vec<String>>| b.map_or("nothing".to_string(), |v| v.join(", "));
    for p in spots.into_iter().filter(|p| !moving || !plain.unsettled.contains(p)) {
        let (a, b) = (plain.boxes.get(p), new.boxes.get(p));
        if a != b {
            left.push(format!("{}{} holds {}, not {}", p.0, p.1, list(b), list(a)));
        }
    }
    let kinds: BTreeSet<&String> = plain.entities.keys().chain(new.entities.keys()).collect();
    for k in kinds {
        let [a, b] = [plain, &new].map(|r| r.entities.get(k).copied().unwrap_or(0));
        if a != b {
            left.push(format!("{b} {k}, not {a}"));
        }
    }
    let mut wrong = new.wrong.clone();
    for (i, (a, b)) in plain.failed.iter().zip(&new.failed).enumerate() {
        match (a, b) {
            (None, Some(why)) if !wrong.contains(why) => wrong.push(format!("operation {i} fails: {why}")),
            (Some(_), None) => wrong.push(format!("operation {i} no longer fails")),
            _ => {}
        }
    }
    let ok = wrong.is_empty() && (!trial.same || parting.is_none() && left.is_empty());
    let mut why = Vec::new();
    if !ok {
        let places = |l: &[Pos]| {
            let more = if l.len() > 5 { format!(" and {} more", l.len() - 5) } else { String::new() };
            format!("{}{more}", l.iter().take(5).map(Pos::to_string).collect::<Vec<_>>().join(", "))
        };
        let lost = [
            (&new.lost.block_events, "the restart lost what was about to happen (a block event) at"),
            (&new.lost.moving, "blocks on the move began their last tick again after the restart at"),
            (&new.lost.torches, "after the restart these torches no longer knew how often they had flickered:"),
        ];
        why.extend(lost.iter().filter(|(l, _)| !l.is_empty()).map(|(l, what)| format!("{what} {}", places(l))));
        let began = c.late.map_or(0, |l| plain.began[l.op]);
        if parting.is_some()
            && c.away.is_none()
            && let Some((least, most)) = drift(plain, &new, a, &b, c, began)
        {
            why.push(match (least, most) {
                (0, n) => format!("every block goes through the same states, up to {n} ticks later"),
                (n, 0) => format!("every block goes through the same states, up to {} ticks sooner", -n),
                (m, n) => format!("every block goes through the same states, from {} ticks sooner to {n} later", -m),
            });
        }
    }
    Outcome { condition, ok, parting, wrong, left, why }
}

/// What a change does in the game that a machine can depend on.
fn means(change: &str) -> String {
    let one = |f: &str| match f {
        "turn" | "mirror" => {
            "neighbours are updated west, east, down, up, north, south, whichever way a machine faces, and blocks are \
             put down in another order"
        }
        "x" | "y" | "z" => {
            "dust updates the blocks around it by the hashes of their positions, and other parts of the machine come \
             to lie in one chunk"
        }
        "seed" => "something is drawn at random",
        "start" => "something goes by the game time, not by when it was set off",
        "late" => "an action meets the machine in another state",
        "levels" => {
            "the Nether and the End tick in an order that can change as the server starts, so what one does reaches \
             the other in the same tick or in the next"
        }
        "restart" => {
            "block events not yet run, the last tick of moving blocks and the flickers of torches are not saved; the \
             scheduled ticks and block entities of a chunk go on in the order of its tables"
        }
        _ => {
            "a chunk that is not loaded stands still while others go on, and what it does not save is lost as in a \
             restart. The game's own code does not save a chunk because of its scheduled ticks, so those nothing \
             marks are lost or run again; Moonrise saves them, but unloads a chunk many ticks after it stops"
        }
    };
    change.split(" + ").map(|f| format!("{f}: {}", one(f))).collect::<Vec<_>>().join("; ")
}

/// Runs `trial` under each of `conditions` on the simulator, on several threads.
/// What came of each condition, but for those that were not done when [`Options::stop`] was set.
fn run_all(data: &Arc<GameData>, trial: &Trial, plain: &Run, list: &[Condition], o: &Options) -> Result<Vec<Outcome>> {
    let threads = match o.threads {
        0 => std::thread::available_parallelism().map_or(1, |n| n.get()),
        n => n,
    };
    let next = AtomicUsize::new(0);
    let own = steps(trial, plain);
    let work = || -> Result<Vec<(usize, Outcome)>> {
        let mut out = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(c) = list.get(i) else { return Ok(out) };
            let done = simulate(data, trial, c, o).and_then(|r| Ok(judge(trial, plain, &own, r, *c)));
            if o.stopped() {
                return Ok(out);
            }
            if done.is_err() {
                next.store(list.len(), Ordering::Relaxed);
            }
            out.push((i, done.with_context(|| format!("with {c}"))?));
        }
    };
    let mut all = std::thread::scope(|s| {
        let running: Vec<_> = (0..threads.min(list.len())).map(|_| s.spawn(work)).collect();
        running.into_iter().map(|t| t.join().expect("a run panicked")).collect::<Result<Vec<_>>>()
    })?
    .concat();
    all.sort_by_key(|(i, _)| *i);
    Ok(all.into_iter().map(|(_, r)| r).collect())
}

fn simulate(data: &Arc<GameData>, trial: &Trial, c: &Condition, o: &Options) -> Result<Run> {
    let mut w = World::sim(data.clone(), trial.seed.wrapping_add(c.seed), Vec::new());
    w.stop = o.stop.clone();
    run(&mut w, trial, c)
}

/// The plain run, and which containers would not rest after it.
fn simulate_plain(data: &Arc<GameData>, trial: &Trial, o: &Options) -> Result<Run> {
    let mut w = World::sim(data.clone(), trial.seed, Vec::new());
    w.stop = o.stop.clone();
    let mut plain = run(&mut w, trial, &Condition::default())?;
    if !plain.boxes.is_empty() {
        let place = Placement::new(trial.setup.area, Turn::NONE, trial.setup.area.min);
        // A hopper moves an item every 8 ticks.
        for _ in 0..3 {
            w.tick(3)?;
            let now = boxes_of(&ends_of(&mut w, trial.setup.area)?, &place);
            let spots = plain.boxes.keys().chain(now.keys());
            plain.unsettled.extend(spots.filter(|p| plain.boxes.get(*p) != now.get(*p)).cloned());
        }
    }
    Ok(plain)
}

/// Tries `trial` on the simulator under the conditions `o` asks for.
pub fn check(data: &Arc<GameData>, trial: &Trial, o: &Options) -> Result<Report> {
    check_axes(data, trial, o, |_| {})
}

/// [`check`] with the values to try changed by `choose` once the plain run has told which there are.
pub fn check_axes(data: &Arc<GameData>, trial: &Trial, o: &Options, choose: impl FnOnce(&mut Axes)) -> Result<Report> {
    let plain = simulate_plain(data, trial, o)?;
    let (mut report, axes, conditions) = begin(data, trial, &plain, o, choose);
    if !report.plain.ok {
        return Ok(report);
    }
    let conditions: Vec<Condition> = conditions.into_iter().flat_map(in_each_system).collect();
    let mut outcomes = run_all(data, trial, &plain, &conditions, o)?;
    if outcomes.len() < conditions.len() {
        // An unloading that passes with one system says nothing of the other.
        let ran: HashSet<Condition> = outcomes.iter().map(|r| r.condition).collect();
        outcomes.retain(|r| !r.ok || in_each_system(r.condition).iter().all(|c| ran.contains(c)));
        let taken = outcomes.iter().map(|r| Condition { system: None, ..r.condition }).collect();
        count(&mut report, trial, &axes, &taken);
    }
    // What fails in company is cut down to what it takes, unless a part of it fails alone.
    let alone = |c: &Condition| c.factors().len() == 1;
    let mut minimal: Vec<Outcome> = outcomes.iter().filter(|r| !r.ok && alone(&r.condition)).cloned().collect();
    let explained = |c: &Condition, known: &[Outcome]| {
        let all = c.factors();
        let alike = |k: &Condition| k.system.is_none_or(|s| c.system == Some(s));
        known.iter().any(|k| alike(&k.condition) && k.condition.factors().iter().all(|f| all.contains(f)))
    };
    for r in outcomes.iter().filter(|r| !r.ok && !alone(&r.condition)) {
        if explained(&r.condition, &minimal) {
            continue;
        }
        let mut best = r.clone();
        loop {
            let parts = best.condition.factors();
            if parts.len() == 1 {
                break;
            }
            let fewer: Vec<Condition> = parts.iter().map(|(f, _)| best.condition.without(f)).collect();
            match run_all(data, trial, &plain, &fewer, o)?.into_iter().find(|r| !r.ok) {
                Some(r) => best = r,
                None => break,
            }
        }
        minimal.push(best);
    }
    // What was cut down with one system may not have been tried with the other.
    let mut others: Vec<Condition> = Vec::new();
    for c in minimal.iter().flat_map(|r| in_each_system(r.condition)) {
        if !others.contains(&c) && !outcomes.iter().chain(&minimal).any(|r| r.condition == c) {
            others.push(c);
        }
    }
    minimal.extend(run_all(data, trial, &plain, &others, o)?.into_iter().filter(|r| !r.ok));
    finish(&mut report, &outcomes, minimal);
    Ok(report)
}

/// A condition that unloads chunks as each system does it, another as it is.
fn in_each_system(c: Condition) -> Vec<Condition> {
    match c.away {
        Some(_) => [ChunkSystem::Vanilla, ChunkSystem::Moonrise].map(|s| Condition { system: Some(s), ..c }).to_vec(),
        None => vec![c],
    }
}

/// The plain run of a trial in some world, to hold runs in that world against one at a time.
pub struct Against<'t> {
    trial: &'t Trial,
    plain: Run,
}

impl<'t> Against<'t> {
    pub fn plain_run(w: &mut World, trial: &'t Trial) -> Result<Against<'t>> {
        Ok(Against { trial, plain: run(w, trial, &Condition::default())? })
    }

    /// What came of the plain run.
    pub fn plain(&self) -> Outcome {
        first(&self.plain)
    }

    /// What comes of `c` in `w`. On the real game an error for what
    /// [`beyond_game`](Condition::beyond_game) tells of, but for `seed`, which changes nothing there.
    pub fn outcome(&self, w: &mut World, c: &Condition) -> Result<Outcome> {
        let new = run(w, self.trial, c).with_context(|| format!("with {c}"))?;
        Ok(judge(self.trial, &self.plain, &steps(self.trial, &self.plain), new, *c))
    }
}

/// Runs `trial` in `w` as it is and then under each condition, and tells what came of each, the
/// plain run first; see [`Against`].
pub fn outcomes_in(w: &mut World, trial: &Trial, conditions: &[Condition]) -> Result<Vec<Outcome>> {
    let against = Against::plain_run(w, trial)?;
    let mut all = vec![against.plain()];
    for c in conditions {
        all.push(against.outcome(w, c)?);
    }
    Ok(all)
}

fn first(plain: &Run) -> Outcome {
    let wrong = plain.wrong.clone();
    Outcome {
        condition: Condition::default(),
        ok: wrong.is_empty(),
        parting: None,
        wrong,
        left: Vec::new(),
        why: Vec::new(),
    }
}

/// The report on the plain run, and the conditions to try after it.
fn begin(
    data: &GameData,
    trial: &Trial,
    plain: &Run,
    o: &Options,
    choose: impl FnOnce(&mut Axes),
) -> (Report, Axes, Vec<Condition>) {
    let outcome = first(plain);
    let mut axes = o.axes.clone().unwrap_or_else(|| Axes::usual(trial, &Course::of(plain), plain.ticks));
    choose(&mut axes);
    let mut conditions = axes.conditions(o.limit);
    conditions.retain(|c| possible(trial, c));
    let singles = axes.singles();
    // [`Axes::conditions`] keeps a tenth for combinations.
    let enough = singles.iter().map(Vec::len).sum::<usize>() * 10 / 9 + 1;
    let mut notes = plain.notes.clone();
    if !conditions.is_empty() && plain.changes.is_empty() {
        notes.push("the plain run changes no block, so there is little to compare".into());
    }
    let restless = beats(&steps(trial, plain), last_act(trial, plain), plain.ticks).len();
    if restless + plain.unsettled.len() > 0 {
        notes.push(format!(
            "{restless} blocks and {} containers never rest: after an unloading only their rhythm is compared, not \
             the beat they are at",
            plain.unsettled.len()
        ));
    }
    if o.axes.is_none() && trial.ops.iter().any(stays) {
        notes.push("unloading is not tried, as a player stays there".into());
    }
    notes.extend(trial.build.as_ref().and_then(|v| misplaced(data, v)));
    let mut report = Report {
        ok: outcome.ok,
        plain: outcome,
        system: ChunkSystem::of(data),
        ticks: plain.ticks,
        tried: 0,
        asked: conditions.len(),
        kinds: Vec::new(),
        leaves: BTreeSet::new(),
        enough,
        failed: 0,
        breaks: Vec::new(),
        parted: 0,
        notes,
    };
    count(&mut report, trial, &axes, &conditions.iter().copied().collect());
    (report, axes, conditions)
}

/// Tells in `report` how much of `axes` the conditions `taken` cover.
fn count(report: &mut Report, trial: &Trial, axes: &Axes, taken: &HashSet<Condition>) {
    let count = |l: &Vec<Condition>| l.iter().filter(|c| taken.contains(c)).count();
    let can = |l: &Vec<Condition>| l.iter().filter(|c| possible(trial, c)).count();
    report.kinds = Kind::ALL.iter().zip(&axes.singles()).map(|(k, l)| (*k, count(l), can(l))).collect();
    // Those with a chunk border in the middle are unloadings as well.
    let moved: Vec<Condition> = axes.also.iter().filter(|c| c.away.is_some()).copied().collect();
    if let Some(unload) = report.kinds.iter_mut().find(|k| k.0 == Kind::Unload) {
        *unload = (Kind::Unload, unload.1 + count(&moved), unload.2 + can(&moved));
    }
    report.leaves = taken.iter().filter_map(|c| c.away).map(|a| (a.after, a.ticks)).collect();
}

fn finish(report: &mut Report, outcomes: &[Outcome], minimal: Vec<Outcome>) {
    // An unloading counts once, with whichever system.
    let either = |c: &Condition| Condition { system: None, ..*c };
    let these = |of: &dyn Fn(&Outcome) -> bool| -> HashSet<Condition> {
        outcomes.iter().filter(|r| of(r)).map(|r| either(&r.condition)).collect()
    };
    let bad = these(&|r| !r.ok);
    let parted = these(&|r| r.parting.is_some() || !r.left.is_empty());
    let once: Vec<Condition> =
        outcomes.iter().map(|r| r.condition).filter(|c| c.system != Some(ChunkSystem::Moonrise)).collect();
    report.tried = once.len();
    report.failed = once.iter().filter(|c| bad.contains(&either(c))).count();
    report.parted = once.iter().map(either).filter(|c| parted.contains(c) && !bad.contains(c)).count();
    report.ok = report.failed == 0;
    let names = |c: &Condition| c.factors().iter().map(|f| f.0).collect::<Vec<_>>().join(" + ");
    let when = |r: &Outcome| (!r.lasts(), r.parting.as_ref().map_or(u32::MAX, |p| p.tick));
    let breaks_with: HashSet<Condition> =
        outcomes.iter().chain(&minimal).filter(|r| !r.ok).map(|r| r.condition).collect();
    for r in minimal {
        let with = |s: &ChunkSystem| breaks_with.contains(&Condition { system: Some(*s), ..r.condition });
        let systems: Vec<ChunkSystem> =
            [ChunkSystem::Vanilla, ChunkSystem::Moonrise].into_iter().filter(with).collect();
        let change = names(&r.condition);
        let parts = r.condition.factors();
        let value = match &parts[..] {
            [(_, v)] => v.clone(),
            _ => either(&r.condition).to_string(),
        };
        match report.breaks.iter_mut().find(|b| b.change == change && b.systems == systems) {
            Some(b) => {
                if !b.values.contains(&value) {
                    b.values.push(value);
                    b.lasting += r.lasts() as usize;
                }
                if when(&r) < when(&b.example) {
                    b.example = r;
                }
            }
            None => {
                let alike = |c: &&Condition| parts.len() == 1 && names(c) == change;
                let tried = once.iter().filter(alike).count();
                report.breaks.push(Break {
                    means: means(&change),
                    change,
                    systems,
                    values: vec![value],
                    tried,
                    lasting: r.lasts() as usize,
                    example: r,
                });
            }
        }
    }
    let all: BTreeSet<&str> = report.breaks.iter().map(|b| b.change.as_str()).collect();
    let others: Vec<&str> = all.iter().copied().filter(|c| *c != "seed").collect();
    if !others.is_empty() && others.len() < all.len() {
        report.notes.push(format!(
            "random numbers decide something here (see `seed`), so breaks by {} may be no more than other draws",
            others.join(", ")
        ));
    }
}

/// Tells of blocks the game itself does not turn or mirror right, as a structure block or a
/// schematic mod would place them; the runs here use true mirror images.
fn misplaced(data: &GameData, v: &Volume) -> Option<String> {
    let mut names = BTreeSet::new();
    let used: BTreeSet<u32> = v.blocks.iter().copied().collect();
    for s in used.iter().map(|i| &v.palette[*i as usize]) {
        let Ok(id) = data.id_of(s) else { continue };
        if Turn::all().any(|t| data.turned(id, t, Style::Game) != data.turned(id, t, Style::Exact)) {
            names.insert(s.short_name().to_string());
        }
    }
    let list: Vec<String> = names.into_iter().collect();
    (!list.is_empty()).then(|| {
        format!(
            "a structure block or a schematic mod does not turn or mirror these as they are here: {}",
            list.join(", ")
        )
    })
}

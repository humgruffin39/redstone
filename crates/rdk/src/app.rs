//! What lasts between calls: the game data, the worlds by name, and the real server once started.

use crate::tools;
use anyhow::{Context, Result, anyhow, bail};
use rdk_bench::{Op, Saved, Setup, World, game_data};
use rdk_core::data::GameData;
use rdk_real::{Instance, Profile, Server, home};
use rdk_sim::{Change, Dimension, Sim};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// The most changes a world remembers; the oldest half goes when there are more.
const MOST_CHANGES: usize = 1_000_000;
/// The most steps of causes a world remembers; the older half goes when there are more.
const MOST_CAUSES: usize = 1_000_000;
/// How many ticks run between two looks at how much is remembered.
const STRETCH: u32 = 500;
/// The longest a call may be told to take.
const MOST_SECONDS: u64 = 86_400;

pub struct App {
    profile: Option<String>,
    data: Option<Arc<GameData>>,
    pub worlds: BTreeMap<String, Bench>,
    server: Option<Server>,
    /// Set from another thread to end the ticks that run now.
    pub stop: Arc<AtomicBool>,
    /// Whether `stop` was set because the call took as long as it may.
    pub late: Arc<AtomicBool>,
    /// How long a call may take that does not say so itself.
    pub limit: Option<Duration>,
    /// Told how work that takes long goes on.
    pub tell: Tell,
    /// How often to tell it.
    pub every: Option<Duration>,
    pub work: Arc<Work>,
}

/// Takes how much is done, of how much, and what to say about it.
pub type Tell = Arc<dyn Fn(u64, u64, &str) + Send + Sync>;

/// How far the call that runs is.
#[derive(Default)]
pub struct Work {
    pub steps: AtomicU64,
    pub all_steps: AtomicU64,
    pub cases: AtomicU64,
    pub all_cases: AtomicU64,
}

impl Work {
    fn begin(&self) {
        [&self.steps, &self.all_steps, &self.cases, &self.all_cases].iter().for_each(|n| n.store(0, Ordering::Relaxed));
    }

    /// How long `left` steps take if `done` of them took `took`, and `least` at the least.
    pub fn guess(took: Duration, done: f64, left: f64, least: Duration) -> Option<String> {
        let s = (done > 0.0).then(|| (took.as_secs_f64() * left / done).max(least.as_secs_f64()))?;
        Some(if s < 100.0 { format!("about {:.0} s", s.max(1.0)) } else { format!("about {:.0} min", s / 60.0) })
    }

    fn told(&self, took: Duration) -> (u64, u64, String) {
        let [steps, all_steps, cases, all_cases] =
            [&self.steps, &self.all_steps, &self.cases, &self.all_cases].map(|n| n.load(Ordering::Relaxed));
        let steps = steps.min(all_steps);
        let took = took.as_secs();
        let text = match (all_cases, all_steps) {
            (0, 0) => format!("{took} s"),
            (0, _) => format!("{steps} of {all_steps} steps, {took} s"),
            _ => format!("{cases} of {all_cases} cases, {} % of their steps, {took} s", 100 * steps / all_steps.max(1)),
        };
        (steps, all_steps, text)
    }
}

/// How much longer than it may take a call is told of: what does not heed `stop` may hang.
const PATIENCE: Duration = Duration::from_secs(600);

/// One world with how it came to be.
pub struct Bench {
    pub world: World<'static>,
    pub setup: Setup,
    pub seed: u64,
    /// Everything done to it since it was made, for the real game to repeat.
    pub ops: Vec<Arc<Op>>,
    pub log: Log,
    pub saves: BTreeMap<String, Save>,
    /// How many of its notes were shown.
    pub told: usize,
    /// The dimensions of the world but the one it is in.
    pub others: Vec<Other>,
}

/// What a [`Bench`] keeps for a dimension its world is not in now.
#[derive(Clone)]
pub struct Other {
    pub dimension: Dimension,
    pub log: Log,
    told: usize,
}

pub struct Save {
    saved: Saved,
    ops: Vec<Arc<Op>>,
    log: Log,
    others: Vec<Other>,
    pub tick: u64,
}

/// The block changes of a world, numbered from its start.
#[derive(Clone, Default)]
pub struct Log {
    changes: Arc<Vec<Change>>,
    /// How many of the first ones are gone.
    pub dropped: usize,
}

impl Log {
    /// One more than the last number there is.
    pub fn end(&self) -> usize {
        self.dropped + self.changes.len()
    }

    pub fn get(&self, number: usize) -> Option<&Change> {
        self.changes.get(number.checked_sub(self.dropped)?)
    }

    /// The changes from `start` on, with their numbers.
    pub fn since(&self, start: usize) -> impl Iterator<Item = (usize, &Change)> {
        let skip = start.saturating_sub(self.dropped).min(self.changes.len());
        self.changes[skip..].iter().enumerate().map(move |(i, c)| (self.dropped + skip + i, c))
    }

    fn add(&mut self, new: Vec<Change>) {
        if new.is_empty() {
            return;
        }
        let all = Arc::make_mut(&mut self.changes);
        all.extend(new);
        if all.len() > MOST_CHANGES {
            let gone = all.len() - MOST_CHANGES / 2;
            all.drain(..gone);
            self.dropped += gone;
        }
    }
}

impl Bench {
    pub fn new(data: Arc<GameData>, setup: Setup, seed: u64, stop: Arc<AtomicBool>) -> Result<Bench> {
        let mut world = World::sim(data, seed, Vec::new());
        world.stop = Some(stop);
        world.reset(&setup)?;
        let all = world.simulator().map(Sim::all_levels).unwrap_or_default();
        let others = all.into_iter().filter(|d| *d != setup.dimension);
        let others = others.map(|dimension| Other { dimension, log: Log::default(), told: 0 }).collect();
        let log = Log::default();
        Ok(Bench { world, setup, seed, ops: Vec::new(), log, saves: BTreeMap::new(), told: 0, others })
    }

    pub fn sim(&self) -> &Sim {
        self.world.simulator().expect("a bench holds a simulated world")
    }

    pub fn tick(&self) -> u64 {
        self.sim().ticks_run()
    }

    /// Does one thing and remembers it.
    pub fn run(&mut self, op: &Op) -> Result<rdk_bench::Done> {
        let before = self.tick();
        let home = self.sim().dimension();
        self.world.go_on()?;
        let done = match op {
            // Long runs go in stretches, so what they leave behind stays small.
            Op::Tick { n } => {
                let mut left = *n;
                let mut result = Ok(());
                while left > 0 && result.is_ok() {
                    let now = left.min(STRETCH);
                    result = self.world.tick(now);
                    left -= now;
                    self.gather();
                }
                result.map(|()| rdk_bench::Done { ticks: *n, ..Default::default() })
            }
            Op::Until { check, max } => self.until(check, *max),
            _ => self.world.run(op),
        };
        let now = self.sim().dimension();
        if let Some(o) = self.others.iter_mut().find(|o| o.dimension == now) {
            std::mem::swap(&mut self.log, &mut o.log);
            std::mem::swap(&mut self.told, &mut o.told);
            o.dimension = home;
        }
        self.gather();
        if matches!(op, Op::Paste(_)) {
            // The world tells every block of a paste as a change, which nobody asks to see.
            self.world.changes()?;
        }
        match &done {
            Ok(_) => self.ops.push(Arc::new(op.clone())),
            // Stopped on the way: the ticks that ran are still part of how the world came to be.
            Err(_) if self.tick() > before => {
                self.ops.push(Arc::new(Op::Tick { n: (self.tick() - before) as u32 }));
            }
            Err(_) => {}
        }
        done
    }

    fn until(&mut self, check: &rdk_bench::Check, max: u32) -> Result<rdk_bench::Done> {
        let watch = check.watch(&mut self.world)?;
        let mut ran = 0;
        loop {
            let now = (max - ran).min(STRETCH);
            let held = self.world.until(&watch, now)?;
            self.gather();
            ran += held.unwrap_or(now);
            let found = watch.found(&mut self.world)?;
            if held.is_some() {
                return Ok(rdk_bench::Done { ticks: ran, failed: false, said: Some(found) });
            }
            if ran >= max {
                let said = Some(format!("not within {max} ticks: {found}"));
                return Ok(rdk_bench::Done { ticks: ran, failed: true, said });
            }
        }
    }

    /// Moves what the simulator recorded into the log.
    fn gather(&mut self) {
        let sim = self.world.simulator_mut().expect("a bench holds a simulated world");
        self.log.add(sim.take_changes());
        let home = sim.dimension();
        for o in &mut self.others {
            sim.enter_level(o.dimension);
            o.log.add(sim.take_changes());
        }
        sim.enter_level(home);
        if sim.causes_kept() > MOST_CAUSES {
            sim.forget_causes(MOST_CAUSES / 2);
        }
    }

    pub fn fork(&self) -> Bench {
        Bench {
            world: self.world.fork().expect("a bench holds a simulated world"),
            setup: self.setup.clone(),
            seed: self.seed,
            ops: self.ops.clone(),
            log: self.log.clone(),
            saves: BTreeMap::new(),
            told: self.told,
            others: self.others.clone(),
        }
    }

    pub fn save(&mut self, name: &str) -> Result<()> {
        let saved = self.world.save()?;
        let (log, others) = (self.log.clone(), self.others.clone());
        let save = Save { saved, ops: self.ops.clone(), log, others, tick: self.tick() };
        self.saves.insert(name.to_string(), save);
        Ok(())
    }

    fn kept(&self, name: &str) -> Result<&Save> {
        self.saves.get(name).ok_or_else(|| {
            let names: Vec<&str> = self.saves.keys().map(String::as_str).collect();
            let there =
                if names.is_empty() { "none was made".into() } else { format!("there are {}", names.join(", ")) };
            anyhow!("no save `{name}`; {there}")
        })
    }

    pub fn restore(&mut self, name: &str) -> Result<()> {
        self.kept(name)?;
        let save = &self.saves[name];
        self.world.restore(&save.saved)?;
        (self.ops, self.log, self.told) = (save.ops.clone(), save.log.clone(), 0);
        self.others = save.others.clone();
        Ok(())
    }

    /// Puts `other`, a fork of this one, to the save `name` of this one.
    pub fn restore_into(&self, name: &str, other: &mut Bench) -> Result<()> {
        let save = self.kept(name)?;
        other.world.restore(&save.saved)?;
        (other.ops, other.log, other.told) = (save.ops.clone(), save.log.clone(), 0);
        other.others = save.others.clone();
        Ok(())
    }
}

impl App {
    pub fn new(profile: Option<String>) -> App {
        App {
            profile,
            data: None,
            worlds: BTreeMap::new(),
            server: None,
            stop: Arc::default(),
            late: Arc::default(),
            limit: None,
            tell: Arc::new(|_, _, _| {}),
            every: None,
            work: Arc::default(),
        }
    }

    /// Runs a tool and returns what it answers.
    pub fn call(&mut self, name: &str, mut args: Value) -> Result<String> {
        let Some(tool) = tools::find(name) else {
            let names: Vec<&str> = tools::ALL.iter().map(|t| t.name).collect();
            bail!("no tool `{name}`; there are {}", names.join(", "));
        };
        let mut limit = self.limit;
        if tools::LONG.contains(&name) {
            // A real server takes a minute to start.
            limit = limit.map(|l| if name == "real" { l * 3 } else { l });
            if let Some(s) = args.as_object_mut().and_then(|a| a.remove("seconds")) {
                let s = s.as_u64().filter(|s| (1..=MOST_SECONDS).contains(s));
                limit = Some(Duration::from_secs(s.with_context(|| format!("`seconds` is from 1 to {MOST_SECONDS}"))?));
            }
        }
        self.late.store(false, Ordering::Relaxed);
        self.work.begin();
        let (end, ended) = mpsc::channel::<()>();
        let (stop, late, work) = (self.stop.clone(), self.late.clone(), self.work.clone());
        let (tell, every) = (self.tell.clone(), self.every);
        let watch = std::thread::spawn(move || {
            let begun = Instant::now();
            // Something is told soon, so that whoever waits knows that it goes on.
            let mut next = every.map(|e| e.min(Duration::from_secs(2)));
            let mut limit = limit;
            let last = limit.map(|l| l + PATIENCE);
            loop {
                let now = begun.elapsed();
                if limit.is_some_and(|l| now >= l) {
                    limit = None;
                    late.store(true, Ordering::Relaxed);
                    stop.store(true, Ordering::Relaxed);
                }
                if let (Some(n), Some(e)) = (next, every)
                    && now >= n
                {
                    let (done, all, text) = work.told(now);
                    tell(done, all, &text);
                    next = Some(now + e).filter(|n| last.is_none_or(|l| *n < l));
                }
                let wake = [next, limit].into_iter().flatten().min().map(|t| t.saturating_sub(begun.elapsed()));
                match ended.recv_timeout(wake.unwrap_or(Duration::from_secs(3600))) {
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    _ => return,
                }
            }
        });
        let run = std::panic::AssertUnwindSafe(|| (tool.run)(self, args));
        let done = std::panic::catch_unwind(run);
        drop(end);
        _ = watch.join();
        let late = self.late.load(Ordering::Relaxed);
        if late {
            self.stop.store(false, Ordering::Relaxed);
        }
        let done = done.unwrap_or_else(|e| {
            let why = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()));
            Err(anyhow!(
                "RDK broke down: {}. The world it worked on may be half changed: restore a save or make it again.",
                why.unwrap_or_default()
            ))
        });
        match done {
            Err(e) if late => {
                let s = limit.map_or(0, |l| l.as_secs());
                Err(e.context(format!("STOPPED after {s} s without a result; ask for less, or give more `seconds`")))
            }
            done => done,
        }
    }

    pub fn profile(&self) -> Result<String> {
        if let Some(p) = &self.profile {
            return Ok(p.clone());
        }
        let all = Profile::list(&home());
        match all.as_slice() {
            [one] => Ok(one.clone()),
            [] => bail!("there is no profile in {}", home().join("profiles").display()),
            _ => bail!("there are several profiles: start rdk with --profile and one of {}", all.join(", ")),
        }
    }

    pub fn data(&mut self) -> Result<Arc<GameData>> {
        if let Some(d) = &self.data {
            return Ok(d.clone());
        }
        let d = game_data(&self.profile()?)?;
        self.data = Some(d.clone());
        Ok(d)
    }

    pub fn bench(&mut self, name: &str) -> Result<&mut Bench> {
        if !self.worlds.contains_key(name) {
            let names: Vec<&str> = self.worlds.keys().map(String::as_str).collect();
            let there = match names.len() {
                0 => ": there are none. If there were, the server was started anew since, and what was not saved to a file with \
                      `blueprint` is lost"
                    .to_string(),
                _ => format!(" (there are {})", names.join(", ")),
            };
            bail!(
                "no world `{name}`{there}; make it with the tool `world`: {{\"action\":\"create\",\"world\":\"{name}\"}}"
            );
        }
        Ok(self.worlds.get_mut(name).expect("just found"))
    }

    /// The real server, started when it does not run yet.
    pub fn server(&mut self) -> Result<&mut Server> {
        if self.server.as_mut().is_some_and(|s| !s.alive()) {
            self.server = None;
        }
        if self.server.is_none() {
            let home = home();
            let tell = self.tell.clone();
            let mut say = |m: &str| tell(0, 0, m);
            let profile = Profile::load(&home, &self.profile()?)?;
            let inst = Instance::prepare(&home, &profile, &mut say).context("cannot prepare the real game")?;
            self.server = Some(Server::launch_unless(&inst, &mut say, Some(self.stop.clone())).context("cannot start the real game")?);
        }
        Ok(self.server.as_mut().expect("just started"))
    }

    /// Whether the real server runs.
    pub fn running(&mut self) -> bool {
        self.server.as_mut().is_some_and(Server::alive)
    }

    pub fn stop_server(&mut self) -> bool {
        self.server.take().map(Server::stop).is_some()
    }
}

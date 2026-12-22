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
use std::sync::atomic::AtomicBool;

/// The most changes a world remembers; the oldest half goes when there are more.
const MOST_CHANGES: usize = 1_000_000;
/// The most steps of causes a world remembers; the older half goes when there are more.
const MOST_CAUSES: usize = 1_000_000;
/// How many ticks run between two looks at how much is remembered.
const STRETCH: u32 = 500;

pub struct App {
    profile: Option<String>,
    data: Option<Arc<GameData>>,
    pub worlds: BTreeMap<String, Bench>,
    server: Option<Server>,
    /// Set from another thread to end the ticks that run now.
    pub stop: Arc<AtomicBool>,
    /// Told how work that takes long goes on.
    pub progress: Box<dyn FnMut(&str)>,
}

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
    /// Whether causes were thrown away to save memory.
    pub forgot: bool,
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
            self.log.forgot = true;
            self.others.iter_mut().for_each(|o| o.log.forgot = true);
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
            progress: Box::new(|_| {}),
        }
    }

    /// Runs a tool and returns what it answers.
    pub fn call(&mut self, name: &str, args: Value) -> Result<String> {
        let Some(tool) = tools::find(name) else {
            let names: Vec<&str> = tools::ALL.iter().map(|t| t.name).collect();
            bail!("no tool `{name}`; there are {}", names.join(", "));
        };
        let run = std::panic::AssertUnwindSafe(|| (tool.run)(self, args));
        std::panic::catch_unwind(run).unwrap_or_else(|e| {
            let why = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()));
            Err(anyhow!(
                "RDK broke down: {}. The world it worked on may be half changed: restore a save or make it again.",
                why.unwrap_or_default()
            ))
        })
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
            let profile = Profile::load(&home, &self.profile()?)?;
            let inst =
                Instance::prepare(&home, &profile, &mut self.progress).context("cannot prepare the real game")?;
            self.server = Some(Server::launch(&inst, &mut self.progress).context("cannot start the real game")?);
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

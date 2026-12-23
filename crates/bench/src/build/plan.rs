//! Finding an order: building greedily from the ground up, taking back every step that sets
//! something off, and building again with what that taught.

use super::rehearse::{again, prepare};
use super::site::{self, Fail, Goal, Site, Task, TaskKind};
use super::{Act, Care, Options, Plan, Step, Trouble, TroubleKind};
use anyhow::Result;
use rdk_core::data::GameData;
use rdk_core::{Area, BlockState, Dir, Pos, Volume};
use rdk_sim::blocks::Kind;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::Arc;

/// How far the rules are bent when nothing more can be done within them, one after another.
mod bend {
    /// Parts wait for what they usually should wait for.
    pub const NONE: u8 = 0;
    /// Parts are tried before what they usually wait for.
    pub const NO_CUSTOM: u8 = 1;
    /// Blocks are put for a moment to click against.
    pub const HELPERS: u8 = 2;
    /// Parts no longer wait for what an earlier try taught.
    pub const FORGET: u8 = 3;
    /// What gets set off, or is in the way, is taken out and put back after.
    pub const TAKE_OUT: u8 = 4;
    /// Pistons may move, if all stands as before after.
    pub const LET_FIRE: u8 = 5;
    pub const LAST: u8 = LET_FIRE;
}

/// The most stuck parts whose way is looked for after each try.
const FREED: usize = 16;

/// For how many parts that cannot be put it is worked out what would have to change.
const ADVISED: usize = 4;

/// How near a block must be to a part to change whether there is a hand for it: a person stands up
/// to 6 blocks away and needs the blocks around the feet.
const REACHES: i32 = 8;

/// Which means there are to get a hand to a part: none, helpers, and taking others out.
fn means(bend: u8) -> usize {
    usize::from(bend >= bend::HELPERS) + usize::from(bend >= bend::TAKE_OUT)
}

struct Search {
    goal: Rc<Goal>,
    opts: Options,
    tasks: Vec<Task>,
    /// By block: its task.
    block: BTreeMap<Pos, usize>,
    /// The tasks from the ground up, in groups in which any may be next.
    groups: Vec<Vec<usize>>,
    /// What each task waits for by custom, and by what earlier tries taught.
    custom: Vec<Vec<usize>>,
    taught: Vec<BTreeSet<usize>>,
    /// Whether each layer is finished, water and all, before the next one is begun.
    layered: bool,
    /// Why a task waits for another.
    reasons: BTreeMap<(usize, usize), String>,
}

/// One try at building everything.
struct Try {
    steps: Vec<Step>,
    order: Vec<usize>,
    stuck: Vec<(usize, Fail)>,
    troubles: Vec<Trouble>,
    /// What a task set off when it was tried too soon, and how many tasks were done the last time.
    hazards: BTreeMap<usize, (Vec<Trouble>, usize)>,
    /// The tasks that were done only by letting something fire.
    bent: Vec<usize>,
}

impl Try {
    fn cost(&self) -> usize {
        let helpers = self.steps.iter().filter(|s| s.helper).count();
        self.stuck.len() * 10_000 + self.troubles.len() * 100 + helpers
    }
}

/// Finds an order to build `design` in.
///
/// Water and lava go in last, where they can wash nothing away, and if parts are left over that way,
/// each layer is finished before the next one closes it in. Where plants wait for water it is the
/// other way round.
pub fn plan(data: &Arc<GameData>, design: &Volume, opts: &Options) -> Result<Plan> {
    let goal = prepare(data, design, opts)?;
    let thirsty = goal.states.keys().any(|&p| goal.drinks(p));
    let mut best: Option<(Search, Try)> = None;
    let mut passes = 0;
    for (layered, most) in [(thirsty, opts.passes), (!thirsty, opts.passes / 2)] {
        if best.as_ref().is_some_and(|(_, t)| t.stuck.is_empty()) {
            break;
        }
        let mut s = Search::new(goal.clone(), opts, layered);
        let mut found: Option<Try> = None;
        for _ in 0..most.max(1) {
            passes += 1;
            let t = s.build();
            opts.go_on()?;
            let learnt = t.cost() > 0 && s.learn(&t);
            if found.as_ref().is_none_or(|b| t.cost() < b.cost()) {
                found = Some(t);
            }
            // The second way goes on only while it is the better one.
            let beaten = best.as_ref().is_some_and(|(_, b)| found.as_ref().is_some_and(|f| f.cost() >= b.cost()));
            if !learnt || beaten {
                break;
            }
        }
        let t = found.expect("built at least once");
        if best.as_ref().is_none_or(|b| t.cost() < b.1.cost()) {
            best = Some((s, t));
        }
    }
    let (s, t) = best.expect("there is a search");
    let mut p = s.report(t, passes);
    s.check(&mut p)?;
    Ok(p)
}

/// Whether a block makes or carries power.
fn powers(kind: Kind, id: &str) -> bool {
    matches!(
        kind,
        Kind::Wire
            | Kind::Repeater
            | Kind::Comparator
            | Kind::RedstoneTorch
            | Kind::RedstoneWallTorch
            | Kind::Lever
            | Kind::Button
            | Kind::PressurePlate
            | Kind::Observer
            | Kind::Target
            | Kind::DetectorRail
            | Kind::DaylightDetector
    ) || id == "minecraft:redstone_block"
}

impl Search {
    fn new(goal: Rc<Goal>, opts: &Options, layered: bool) -> Search {
        let tasks = Site::tasks(&goal);
        let of = |k: TaskKind| -> BTreeMap<Pos, usize> {
            tasks.iter().enumerate().filter(|(_, t)| t.kind == k).map(|(i, t)| (t.at, i)).collect()
        };
        let block = of(TaskKind::Block);
        let fluid = of(TaskKind::Fluid);
        // Where the fluid of each source gets to in the finished design, and from which sources
        // there is fluid at each place.
        let runs: BTreeMap<usize, BTreeSet<Pos>> = fluid.iter().map(|(&p, &i)| (i, goal.flow(p))).collect();
        let mut wets: BTreeMap<Pos, Vec<usize>> = BTreeMap::new();
        runs.iter().for_each(|(&i, r)| r.iter().for_each(|p| wets.entry(*p).or_default().push(i)));
        let kind = |p: Pos| goal.state(p).map(|s| goal.ground.kind(s));
        let id = |p: Pos| goal.state(p).map_or("", |s| goal.data.block_of(s).id.as_str());
        let facing = |p: Pos| goal.state(p).and_then(|s| goal.data.get(s, "facing")).and_then(Dir::parse);
        let watches = |p: Pos| facing(p).filter(|_| kind(p) == Some(Kind::Observer)).map(|d| p.offset(d));
        let mut groups: BTreeMap<(u8, i32, u8), Vec<usize>> = BTreeMap::new();
        let mut custom = Vec::new();
        for (i, t) in tasks.iter().enumerate() {
            let k = kind(t.at).unwrap_or(Kind::Plain);
            let class = match k {
                _ if id(t.at) == "minecraft:redstone_block" => 3,
                Kind::Plain | Kind::Snowy | Kind::Stairs | Kind::Wall => 0,
                Kind::Tnt => 7,
                Kind::Observer => 5,
                Kind::Piston => 4,
                Kind::Falling | Kind::ConcretePowder => 1,
                Kind::Rail | Kind::PoweredRail | Kind::DetectorRail => 6,
                k if powers(k, id(t.at)) => 3,
                _ => 2,
            };
            let wet_first = t.kind == TaskKind::Block && goal.wet_first(t.at);
            let phase = if wet_first { TaskKind::Fluid } else { t.kind } as u8;
            let key = match t.kind {
                _ if layered && phase == TaskKind::Fluid as u8 => (0, t.at.y, 8),
                TaskKind::Block if goal.drinks(t.at) => (if layered { 0 } else { phase + 1 }, t.at.y, 9),
                // What sets a clock of hoppers going is the last to be filled.
                TaskKind::Fill if goal.churn.contains(&t.at) => (phase, i32::MAX, u8::from(goal.pushes(t.at))),
                _ => (phase, t.at.y, if phase == 0 { class } else { 0 }),
            };
            groups.entry(key).or_default().push(i);
            let mut waits: Vec<Pos> = Vec::new();
            match t.kind {
                TaskKind::Block if wet_first => {
                    waits.extend(Area::point(t.at).grow(1).iter().filter(|p| !goal.wet_first(*p)))
                }
                TaskKind::Block => {
                    let near = Area::point(t.at).grow(2);
                    // What it stands on, which nothing but its fall would tell.
                    if matches!(k, Kind::Falling | Kind::ConcretePowder) {
                        waits.push(t.at.below());
                    }
                    if let Some(seen) = watches(t.at).filter(|p| watches(*p) != Some(t.at)) {
                        waits.push(seen);
                    }
                    if matches!(k, Kind::Piston | Kind::Tnt) {
                        // The layer above would close the way to it, so it waits for none of that.
                        waits.extend(near.iter().filter(|&p| {
                            p != t.at
                                && !(layered && p.y > t.at.y)
                                && kind(p).is_some_and(|k| powers(k, id(p)))
                                && watches(p) != Some(t.at)
                        }));
                    }
                }
                // What the fluid would run away through.
                TaskKind::Fluid if layered => {
                    let ways = [Dir::Down, Dir::North, Dir::South, Dir::West, Dir::East];
                    waits.extend(runs[&i].iter().flat_map(|p| ways.map(|d| p.offset(d))));
                    waits.push(t.at);
                }
                TaskKind::Fluid => waits.extend(Area::point(t.at).grow(1).iter()),
                TaskKind::Fill => waits.extend(Area::point(t.at).grow(2).iter()),
                TaskKind::Switch => waits.extend(goal.states.keys()),
            }
            if t.kind == TaskKind::Fluid {
                waits.retain(|&p| !goal.drinks(p));
            }
            let mut before: Vec<usize> = waits.into_iter().filter_map(|p| block.get(&p).copied()).collect();
            if t.kind == TaskKind::Block && goal.drinks(t.at) {
                let water = goal.drinks_from(t.at);
                before.extend(water.iter().filter_map(|p| wets.get(p)).flatten());
                before.extend(water.iter().filter(|p| goal.wet_first(**p)).filter_map(|p| block.get(p)));
            }
            before.retain(|&j| j != i);
            custom.push(before);
        }
        let taught = vec![BTreeSet::new(); tasks.len()];
        let groups = groups.into_values().collect();
        Search { goal, opts: opts.clone(), tasks, block, groups, custom, taught, layered, reasons: BTreeMap::new() }
    }

    fn ready(&self, i: usize, done: &[bool], bend: u8) -> bool {
        // What is to hold the water stands first, whatever happens.
        let task = self.tasks[i];
        if task.kind != TaskKind::Block && self.block.get(&task.at).is_some_and(|&j| !done[j]) {
            return false;
        }
        (bend >= bend::NO_CUSTOM || self.custom[i].iter().all(|&j| done[j]))
            && (bend >= bend::FORGET || self.taught[i].iter().all(|&j| done[j]))
    }

    /// Builds everything once, as well as it goes.
    fn build(&self) -> Try {
        let mut site = Site::new(self.goal.clone(), &self.opts);
        let n = self.tasks.len();
        let mut done = vec![false; n];
        let mut failed = vec![false; n];
        let mut why: HashMap<usize, Fail> = HashMap::new();
        let mut out = Try {
            steps: Vec::new(),
            order: Vec::new(),
            stuck: Vec::new(),
            troubles: Vec::new(),
            hazards: BTreeMap::new(),
            bent: Vec::new(),
        };
        let mut left: Vec<Vec<usize>> = self.groups.clone();
        let mut last = self.goal.design.area.min;
        let (mut bend, mut progress) = (bend::NONE, false);
        // How many parts were done when there was last no hand for a part, by the means there were,
        // and when something was last done near it: until then trying again is no use.
        let mut hopeless: [Vec<Option<usize>>; 3] = std::array::from_fn(|_| vec![None; n]);
        let mut stirred = vec![0; n];
        let worth = |i: usize, bend: u8, hopeless: &[Vec<Option<usize>>; 3], stirred: &[usize]| {
            // To look for a gap once is enough, for it takes long.
            hopeless[means(bend)][i].is_none_or(|n| n < stirred[i] && means(bend) < 2)
        };
        loop {
            let next = left.iter().find_map(|g| {
                g.iter()
                    .copied()
                    .filter(|&i| !failed[i] && self.ready(i, &done, bend) && worth(i, bend, &hopeless, &stirred))
                    .min_by_key(|&i| {
                        let p = self.tasks[i].at;
                        (p.manhattan(last), p)
                    })
            });
            // What hangs in the air gets a block to click against before the layer above closes it in.
            let hangs = |j: &usize| {
                let t = self.tasks[*j];
                t.kind == TaskKind::Block
                    && next.is_none_or(|i| self.tasks[i].at.y > t.at.y)
                    && why.get(j).is_some_and(|f| f.why() == site::NOTHING_NEAR)
                    && self.ready(*j, &done, bend::NONE)
                    && worth(*j, bend::HELPERS, &hopeless, &stirred)
            };
            let hanging = if self.layered && bend == bend::NONE {
                let all = (0..n).filter(|&j| failed[j] && !done[j]).filter(hangs);
                all.min_by_key(|&j| (self.tasks[j].at.y, self.tasks[j].at.manhattan(last), self.tasks[j].at))
            } else {
                None
            };
            let (next, bend_now) = if hanging.is_some() { (hanging, bend::HELPERS) } else { (next, bend) };
            let Some(i) = next else {
                if progress {
                    (bend, progress) = (bend::NONE, false);
                } else if bend < bend::LAST {
                    bend += 1;
                } else {
                    break;
                }
                failed.fill(false);
                continue;
            };
            if self.opts.stopped() {
                break;
            }
            let before = site.save();
            let culprits = out.hazards.get(&i).map(|h| h.0.clone()).unwrap_or_default();
            match self.attempt(&mut site, i, bend_now, &culprits) {
                Ok((steps, troubles)) => {
                    let first = out.steps.len();
                    out.steps.extend(steps);
                    if !troubles.is_empty() {
                        out.bent.push(i);
                    }
                    out.troubles.extend(troubles.into_iter().map(|t| Trouble { step: Some(first), ..t }));
                    done[i] = true;
                    out.order.push(i);
                    left.iter_mut().for_each(|g| g.retain(|&j| j != i));
                    last = self.tasks[i].at;
                    progress = true;
                    // What stands near it may go now.
                    for (j, f) in failed.iter_mut().enumerate().filter(|(j, _)| !done[*j]) {
                        let d = self.tasks[j].at - last;
                        let far = d.x.abs().max(d.y.abs()).max(d.z.abs());
                        *f &= far > 2;
                        if far <= REACHES {
                            stirred[j] = out.order.len();
                        }
                    }
                }
                Err((fail, troubles)) => {
                    site.restore(before);
                    failed[i] = true;
                    if matches!(fail, Fail::NoHand(_)) {
                        hopeless[..=means(bend_now)].iter_mut().for_each(|h| h[i] = Some(out.order.len()));
                    }
                    why.insert(i, fail);
                    if !troubles.is_empty() {
                        out.hazards.insert(i, (troubles, out.order.len()));
                    }
                }
            }
        }
        self.touch_up(&mut site, &done, &mut out);
        for i in (0..n).filter(|&i| !done[i]) {
            let fail = why.remove(&i).unwrap_or_else(|| Fail::NoHand("what it waits for cannot be put".into()));
            out.stuck.push((i, fail));
        }
        out.steps.extend(site.entities());
        out
    }

    /// Takes out what took another shape from the neighbours it had then, such as rails that bent to
    /// meet, and puts it once more now that those stand.
    fn touch_up(&self, site: &mut Site, done: &[bool], out: &mut Try) {
        let moves = |p: &Pos| self.goal.restless.contains(p) || self.goal.runs.contains(p);
        let wrong = |site: &Site| -> Vec<(Pos, String)> {
            let put = self.block.iter().filter(|(p, i)| done[**i] && !moves(p));
            put.filter_map(|(&p, _)| Some((p, self.goal.fault(p, site.sim.get(p))?.1))).collect()
        };
        let mut at: Vec<Pos> = wrong(site).into_iter().map(|w| w.0).collect();
        for _ in 0..if at.is_empty() { 0 } else { 2 } {
            let before = site.save();
            let mut steps: Vec<Step> = at.iter().map(|&p| site.take_out(p)).collect();
            let fine = at.iter().all(|&p| {
                site.settle();
                site.attempt(Task { kind: TaskKind::Block, at: p }).map(|s| steps.extend(s)).is_ok()
            });
            if fine && site.settle().is_empty() && wrong(site).is_empty() {
                out.steps.extend(steps);
                return;
            }
            site.restore(before);
            // The one that must not bend may have to go in last instead.
            at.reverse();
        }
        for (at, what) in wrong(site) {
            let what = format!("it ends as {what}");
            out.troubles.push(Trouble { at, kind: TroubleKind::Differs, what, step: None, why: None });
        }
    }

    /// Does one task and lets the world come to rest. What goes wrong is an error, or trouble to
    /// be told of when the rules are bent so far.
    #[allow(clippy::type_complexity)]
    fn attempt(
        &self,
        site: &mut Site,
        i: usize,
        bend: u8,
        culprits: &[Trouble],
    ) -> Result<(Vec<Step>, Vec<Trouble>), (Fail, Vec<Trouble>)> {
        let task = self.tasks[i];
        let (mut steps, mut troubles) = (Vec::new(), Vec::new());
        let mut taken: Vec<Task> = Vec::new();
        if bend >= bend::TAKE_OUT {
            // What the last attempt set off is out of the way meanwhile.
            for t in culprits {
                let Some(&j) = self.block.get(&t.at).filter(|_| site.done.contains(&t.at)) else { continue };
                let step = Step {
                    at: t.at,
                    act: Act::Remove,
                    hand: None,
                    makes: "air".into(),
                    helper: false,
                    note: Some("taken out for a moment, and put back".into()),
                };
                if site.redo(&step).is_ok() {
                    steps.push(step);
                    taken.push(self.tasks[j]);
                    troubles.extend(self.rest(site, bend)?);
                }
            }
        }
        let did = match site.attempt(task) {
            Err(Fail::NoHand(why)) if bend >= bend::TAKE_OUT => {
                let (did, more) = self.through_a_gap(site, i, bend).ok_or((Fail::NoHand(why), Vec::new()))?;
                troubles.extend(more);
                did
            }
            Err(Fail::NoHand(why)) if bend >= bend::HELPERS && task.kind == TaskKind::Block => site
                .block_somehow(task.at, &self.opts.helper)
                .map_err(|f| (Fail::NoHand(format!("{why}; with a helper: {}", f.why())), Vec::new()))?,
            // The click was made but something came of it.
            Err(Fail::Refused(why)) => {
                let mut troubles = site.settle();
                if troubles.is_empty() {
                    let kind = TroubleKind::Broke;
                    troubles.push(Trouble { at: task.at, kind, what: why.clone(), step: None, why: None });
                }
                return Err((Fail::Refused(why), troubles));
            }
            did => did.map_err(|f| (f, Vec::new()))?,
        };
        steps.extend(did);
        troubles.extend(self.rest(site, bend)?);
        for t in taken {
            steps.extend(site.attempt(t).map_err(|f| (f, culprits.to_vec()))?);
            troubles.extend(self.rest(site, bend)?);
        }
        Ok((steps, troubles))
    }

    /// Does the task through a gap: a plain block between it and where a person can be is
    /// taken out and put back after.
    fn through_a_gap(&self, site: &mut Site, i: usize, bend: u8) -> Option<(Vec<Step>, Vec<Trouble>)> {
        let task = self.tasks[i];
        let plain = |p: &Pos| {
            let kind = self.goal.state(*p).map(|s| self.goal.ground.kind(s));
            *p != task.at
                && site.done.contains(p)
                && matches!(kind, Some(Kind::Plain | Kind::Stairs))
                && Dir::ALL.iter().any(|d| site.access.open(p.offset(*d)))
                // Nobody would notice what falls off it there.
                && !Dir::ALL.iter().any(|d| self.goal.restless.contains(&p.offset(*d)))
        };
        let mut near: Vec<Pos> = Area::point(task.at).grow(2).iter().filter(plain).collect();
        near.sort_by_key(|p| p.manhattan(task.at));
        near.into_iter().find_map(|p| {
            let before = site.save();
            let mut through = || {
                let out = Step {
                    at: p,
                    act: Act::Remove,
                    hand: None,
                    makes: "air".into(),
                    helper: false,
                    note: Some("taken out for a moment, and put back".into()),
                };
                site.redo(&out).ok()?;
                let (mut steps, mut troubles) = (vec![out], self.rest(site, bend).ok()?);
                for t in [task, Task { kind: TaskKind::Block, at: p }] {
                    steps.extend(site.attempt(t).ok()?);
                    troubles.extend(self.rest(site, bend).ok()?);
                }
                Some((steps, troubles))
            };
            let did = through();
            if did.is_none() {
                site.restore(before);
            }
            did
        })
    }

    /// Lets the world rest after a step; the troubles that may be let pass come back.
    fn rest(&self, site: &mut Site, bend: u8) -> Result<Vec<Trouble>, (Fail, Vec<Trouble>)> {
        let troubles = site.settle();
        let passes =
            |t: &Trouble| bend >= bend::LET_FIRE && matches!(t.kind, TroubleKind::Fired | TroubleKind::Running);
        match troubles.iter().find(|t| !passes(t)) {
            None => Ok(troubles),
            Some(t) => Err((Fail::Refused(format!("it sets off {}: {}", t.at, t.what)), troubles)),
        }
    }

    /// Takes from a try which parts must wait for which; whether there was anything new.
    fn learn(&mut self, t: &Try) -> bool {
        let mut new = false;
        // What was set off goes in after what set it off.
        let unsolved: Vec<usize> = t.stuck.iter().map(|s| s.0).chain(t.bent.iter().copied()).collect();
        for &i in &unsolved {
            for trouble in t.hazards.get(&i).into_iter().flat_map(|h| &h.0) {
                let Some(&j) = self.block.get(&trouble.at).filter(|&&j| j != i) else { continue };
                new |= self.teach(j, i, &format!("else {} at {}", trouble.what, trouble.at));
            }
        }
        // What closed the way to a part goes in after that part. Water first, which others need.
        let mut shut: Vec<usize> = t
            .stuck
            .iter()
            .filter(|(i, f)| matches!(f, Fail::NoHand(_)) && !t.hazards.contains_key(i))
            .map(|s| s.0)
            .collect();
        shut.sort_by_key(|&i| self.tasks[i].kind != TaskKind::Fluid);
        for i in shut.into_iter().take(FREED) {
            if let Some(j) = self.closer(t, i) {
                new |= self.teach(j, i, "it closes the way to it");
            }
        }
        new
    }

    /// Makes `late` wait for `early`, unless that waits for it already.
    fn teach(&mut self, late: usize, early: usize, why: &str) -> bool {
        let mut seen = BTreeSet::from([early]);
        let mut queue = vec![early];
        while let Some(i) = queue.pop() {
            if i == late {
                return false;
            }
            queue.extend(self.taught[i].iter().copied().filter(|j| seen.insert(*j)));
        }
        let new = self.taught[late].insert(early);
        if new {
            self.reasons.insert((late, early), why.to_string());
        }
        new
    }

    /// The site after the tasks of `order`. Only where blocks stand matters here, so nothing gets to
    /// react, and what the task `i` needs water for finds it there.
    fn stood(&self, order: &[usize], i: usize) -> Site {
        let wet = self.goal.drinks(self.tasks[i].at) || self.goal.wet_first(self.tasks[i].at);
        let mut site = Site::new(self.goal.clone(), &self.opts);
        site.done.extend(order.iter().map(|&j| self.tasks[j].at));
        for (&p, &s) in &self.goal.states {
            if site.is_done(p) || wet && self.goal.is(s).is("water") {
                site.sim.put(p, s);
            }
        }
        let runs = self.goal.design.solid().filter(|(p, s)| wet && s.is("water") && self.goal.state(*p).is_none());
        for (p, s) in runs {
            if let Ok(id) = self.goal.data.id_of(s) {
                site.sim.put(p, id);
            }
        }
        let placed: Vec<Pos> = self.goal.states.keys().copied().filter(|&p| site.is_done(p)).collect();
        site.access.refresh(&site.sim, placed);
        site
    }

    /// Whether the task `i` can be done on a site made by [`Search::stood`].
    fn fits_in(&self, site: &mut Site, i: usize) -> bool {
        let task = self.tasks[i];
        if task.kind == TaskKind::Fluid && self.goal.state(task.at).is_some_and(|s| self.goal.is(s).is("water")) {
            site.sim.put(task.at, self.goal.data.id_of(&BlockState::air()).expect("there is air"));
        }
        site.attempt(task).is_ok()
    }

    /// What to change about the design so that the stuck tasks could be done, for a few of them.
    fn advise(&self, t: &Try) -> HashMap<usize, String> {
        let mut out = HashMap::new();
        let shut = t.stuck.iter().filter(|(_, f)| matches!(f, Fail::NoHand(_))).take(ADVISED);
        for &(i, _) in shut {
            let (at, mut site) = (self.tasks[i].at, self.stood(&t.order, i));
            let mut ways: Vec<usize> = Vec::new();
            let mut near: Vec<Pos> = Area::point(at).grow(2).iter().filter(|p| *p != at).collect();
            near.sort_by_key(|p| p.manhattan(at));
            for j in near.into_iter().filter_map(|p| self.block.get(&p).copied()).filter(|j| t.order.contains(j)) {
                let before = site.save();
                let p = self.tasks[j].at;
                site.sim.put(p, self.goal.data.id_of(&BlockState::air()).expect("there is air"));
                site.access.refresh(&site.sim, [p]);
                if self.fits_in(&mut site, i) {
                    ways.push(j);
                }
                site.restore(before);
                if ways.len() == 3 {
                    break;
                }
            }
            let names: Vec<String> =
                ways.iter().map(|&j| format!("{} at {}", self.name(j), self.tasks[j].at)).collect();
            let what = if !names.is_empty() {
                format!("it could be put if this were left open or could go in later: {}", names.join(", or "))
            } else if let Some(j) = self.closer(t, i) {
                format!("the last block that closes the way to it is {} at {}", self.name(j), self.tasks[j].at)
            } else {
                "nothing around it is in the way; it needs a block to click against or another way round".into()
            };
            out.insert(i, what);
        }
        out
    }

    /// The block after which the stuck task `i` could no longer be done.
    fn closer(&self, t: &Try, i: usize) -> Option<usize> {
        let could = |n: usize| {
            let mut site = self.stood(&t.order[..n], i);
            self.fits_in(&mut site, i)
                || self.tasks[i].kind == TaskKind::Block
                    && site.block_somehow(self.tasks[i].at, &self.opts.helper).is_ok()
        };
        let all = t.order.len();
        // Back in growing strides to when it still could, then to the very step.
        let (mut no, mut stride) = (all, 1);
        let mut yes = loop {
            if no == 0 {
                return None;
            }
            let n = no.saturating_sub(stride);
            if could(n) {
                break n;
            }
            (no, stride) = (n, stride * 2);
        };
        while no - yes > 1 {
            let mid = (no + yes) / 2;
            if could(mid) { yes = mid } else { no = mid }
        }
        t.order.get(yes).copied()
    }

    fn name(&self, i: usize) -> String {
        let t = self.tasks[i];
        let id = self.goal.state(t.at).map_or("air", |s| self.goal.data.block_of(s).id.as_str());
        id.trim_start_matches("minecraft:").to_string()
    }

    /// Builds once more by the plan's steps alone and adds what comes out otherwise than designed,
    /// so that a plan without troubles is one that was seen to work.
    fn check(&self, p: &mut Plan) -> Result<()> {
        let r = again(&self.goal, &p.steps, &self.opts)?;
        let mut known: BTreeSet<Pos> = p.troubles.iter().map(|t| t.at).collect();
        let mut add = |at: Pos, kind, what: String, step, why| {
            if known.insert(at) {
                p.troubles.push(Trouble { at, kind, what, step, why });
            }
        };
        for t in r.troubles {
            add(t.at, t.kind, t.what, t.step, t.why);
        }
        let unstable: BTreeSet<Pos> = r.unstable.iter().copied().collect();
        for d in r.outcome.differences() {
            let mut what = format!("the finished build differs, {}: {}", d.fault.name(), d.what);
            if unstable.contains(&d.at) {
                what += "; the design rests as drawn only until a neighbour changes";
            }
            add(d.at, TroubleKind::Differs, what, None, None);
        }
        for i in r.inputs.iter().filter(|i| !i.same) {
            let how = if i.order_only { "only in the order within a tick" } else { "from the design" };
            let what = format!("using the {} works differently, {how}: {}", i.block, i.first.as_deref().unwrap_or(""));
            add(i.at, TroubleKind::Differs, what, None, None);
        }
        p.outcome = Some(r.outcome);
        p.inputs = r.inputs;
        (p.restless, p.stale) = (r.restless, r.stale);
        Ok(())
    }

    /// The blocks that no step makes, which nobody would miss otherwise.
    fn unmade(&self) -> Vec<Trouble> {
        let goal = &self.goal;
        let mut out = Vec::new();
        for (&at, &s) in &goal.states {
            let r = &goal.recipes[&at];
            let state = goal.is(s);
            let name = state.short_name();
            let other = match (state.get("half"), state.get("part"), state.get("facing").and_then(Dir::parse)) {
                (Some("upper"), ..) => Some(at.below()),
                (_, Some("head"), Some(d)) => Some(at.offset(d.opposite())),
                _ => None,
            };
            let what = match (other, &r.note) {
                (Some(q), _) if goal.state(q).is_some_and(|o| goal.data.state(o).block == goal.data.state(s).block) => {
                    continue;
                }
                (Some(q), _) => format!("{name} comes with its other half, which the design does not have at {q}"),
                (None, Some(note)) if r.unobtainable || r.item.is_none() && r.then.is_empty() && !r.water => {
                    note.clone()
                }
                _ => continue,
            };
            out.push(Trouble { at, kind: TroubleKind::Unplaced, what, step: None, why: None });
        }
        out
    }

    fn report(&self, t: Try, passes: usize) -> Plan {
        let mut cares: Vec<Care> = Vec::new();
        let when: HashMap<usize, usize> = t.order.iter().enumerate().map(|(n, &i)| (i, n)).collect();
        let mut care = |late: usize, early: usize, why: String| {
            if when.get(&late) > when.get(&early) && when.contains_key(&early) {
                let (at, after) = (self.tasks[late].at, self.tasks[early].at);
                if !cares.iter().any(|c| c.at == at && c.after == after) {
                    cares.push(Care { at, block: self.name(late), after, after_block: self.name(early), why });
                }
            }
        };
        for (&(late, early), why) in &self.reasons {
            care(late, early, why.clone());
        }
        // A part that was tried too soon waited for something put since the last time.
        for (i, (troubles, tried)) in &t.hazards {
            let Some(&n) = when.get(i) else { continue };
            let near = |j: usize| self.tasks[j].at.manhattan(self.tasks[*i].at);
            let Some(j) = t.order[*tried..n].iter().copied().min_by_key(|&j| near(j)) else { continue };
            let what = &troubles[0];
            care(*i, j, format!("too soon, {} at {}", what.what, what.at));
        }
        let advice = self.advise(&t);
        let mut troubles = self.unmade();
        troubles.extend(t.troubles);
        for (i, fail) in t.stuck {
            let what = if self.tasks[i].kind == TaskKind::Fluid { "the water or lava".into() } else { self.name(i) };
            let mut what = format!("{what} cannot be put: {}", fail.why());
            if let Some(a) = advice.get(&i) {
                what += &format!("; {a}");
            }
            troubles.push(Trouble { at: self.tasks[i].at, kind: TroubleKind::Unplaced, what, step: None, why: None });
        }
        Plan { steps: t.steps, cares, troubles, passes, ..Plan::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A torch in a closed box: a wall that goes in later opens the way to it.
    #[test]
    fn a_part_shut_in_tells_what_shuts_it_in() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let data = Arc::new(GameData::from_json(&std::fs::read_to_string(path).unwrap()).unwrap());
        let (box_of_stone, inside) = (Area::new(Pos::ZERO, Pos::new(2, 2, 2)), Pos::new(1, 1, 1));
        let mut v = Volume::new(box_of_stone);
        for p in box_of_stone.iter() {
            v.set(p, BlockState::parse(if p == inside { "redstone_torch[lit=true]" } else { "stone" }).unwrap());
        }
        let opts = Options::default();
        let s = Search::new(prepare(&data, &v, &opts).unwrap(), &opts, false);
        let i = s.block[&inside];
        let order: Vec<usize> = (0..s.tasks.len()).filter(|&j| j != i).collect();
        let stuck = vec![(i, Fail::NoHand("no".into()))];
        let (steps, troubles, bent) = (Vec::new(), Vec::new(), Vec::new());
        let t = Try { steps, order, stuck, troubles, hazards: BTreeMap::new(), bent };
        let said = &s.advise(&t)[&i];
        assert!(said.starts_with("it could be put if this were left open or could go in later: stone at "), "{said}");
    }
}

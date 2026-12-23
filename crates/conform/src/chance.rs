//! Telling a real disagreement from one of chance.
//!
//! What the game draws by chance, such as the slot a dispenser fires, comes out differently in
//! every run, and two runs of the game may still happen to be alike. So where the simulator parts
//! from them, it draws again, tick by tick, until it does what the game did ([`Case::follow`]).
//! Everything between two draws has to be the same all along: a difference no draw explains stops
//! it there, whatever came before. And what only the simulator leaves to chance is a disagreement
//! too, so the game has to be seen doing otherwise at the same place ([`rule`]).

use crate::report::differences;
use crate::{Case, Event, Mismatch, Run, SimWorld, Step, compare};
use anyhow::Result;
use rdk_bench::{ORIGIN, event_of};
use rdk_core::data::GameData;
use std::cell::Cell;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// How many more runs of the game may be asked for: two outcomes as likely as each other all come
/// out alike once in 64 times.
const MORE_RUNS: usize = 6;
/// The moves spent on drawing again at a place that nothing shows to be one of chance.
const FEW: usize = 2_000;
/// The moves one run of the game may take at all the places that came out in more than one way, in
/// the game or the simulator: a thrown item may arrive in a given tick once in hundreds of times.
const MOST: usize = 200_000;
/// The moments that get [`FAVOUR`] times as many moves as the others: the latest ones from which a
/// draw changed what happens at the place, or anything before it as long as none did that.
const FAVOURED: usize = 3;
const FAVOUR: usize = 32;

/// Moves between the moments kept, since a big machine takes longer to copy than to run a tick.
const EVERY: usize = 16;

/// Where the simulator got with drawing again.
pub struct Followed {
    /// The simulator's trace: the game's as far as it could follow, then its own.
    pub events: Vec<Event>,
    /// Where it could follow no further.
    pub stuck: Option<Mismatch>,
    /// Whether it did the same at that place each time it drew.
    pub always: bool,
    /// How many times it drew there in vain.
    pub tries: usize,
    /// The places where it parted from the game until it drew again.
    pub drawn: Vec<Mismatch>,
}

/// A run stopped between two of its moves: the ticks and the steps of its case.
#[derive(Clone)]
struct Point {
    world: SimWorld,
    /// Moves made.
    at: usize,
    /// Changes made, every one as the game's.
    seen: usize,
}

/// What drawing again at a place came to.
struct Search {
    /// The moment drawn again from, and the run that does as the game did.
    found: Option<(usize, Point)>,
    always: bool,
    tries: usize,
}

struct Follower<'a> {
    case: &'a Case,
    game: &'a [Event],
    /// The step of each move, and the tick it ends in.
    moves: Vec<(usize, u64)>,
}

impl Follower<'_> {
    /// Makes the next move and returns its changes.
    fn step(&self, p: &mut Point) -> Result<Vec<Event>> {
        let i = self.moves[p.at].0;
        p.at += 1;
        let sim = p.world.home();
        match &self.case.steps[i] {
            Step::Wait { .. } => sim.run(1),
            step => self.case.sim_step(sim, i, step, &mut Vec::new())?,
        }
        let changes = sim.take_changes();
        Ok(changes.iter().map(|c| event_of(sim.data(), c, ORIGIN)).collect())
    }

    /// Makes the next move, and returns where it parts from the game, if it does.
    fn advance(&self, p: &mut Point) -> Result<Option<Mismatch>> {
        let made = self.step(p)?;
        let rest = &self.game[p.seen..];
        let same = made.iter().zip(rest).take_while(|(a, b)| a == b).count();
        let index = p.seen + same;
        // The game may do more in this tick, unless a step comes next, which acts in it as well.
        let now = self.moves[p.at - 1].1;
        let over = self.moves.get(p.at).is_none_or(|m| m.1 > now);
        let missing = over && rest.get(same).is_some_and(|e| p.at == self.moves.len() || e.0 <= now);
        if same < made.len() || missing {
            let before = self.game[index.saturating_sub(3)..index].to_vec();
            return Ok(Some(Mismatch { index, game: rest.get(same).cloned(), sim: made.get(same).cloned(), before }));
        }
        p.seen = index;
        Ok(None)
    }

    /// Makes moves until `to` of them are made, or one parts from the game.
    fn advance_to(&self, p: &mut Point, to: usize) -> Result<Option<Mismatch>> {
        while p.at < to {
            if let Some(m) = self.advance(p)? {
                return Ok(Some(m));
            }
        }
        Ok(None)
    }

    /// Draws again from the moments `kept` until a run does as the game did up to move `to`, or, at
    /// a place of chance, until none of the moves `left` are.
    fn search(
        &self,
        kept: &mut Vec<Point>,
        to: usize,
        parted: &Mismatch,
        varies: bool,
        left: &mut usize,
        seed: &mut u64,
    ) -> Result<Search> {
        // A world can be handed to a thread, but not looked at by two.
        let moments: Vec<Mutex<Point>> = std::mem::take(kept).into_iter().map(Mutex::new).collect();
        let length: Vec<usize> = moments.iter().map(|p| to - p.lock().expect("a moment").at).collect();
        // How much a draw from each has changed: nothing, something, or the place itself.
        let mut changed = vec![0; moments.len()];
        let mut outcomes = vec![parted.sim.clone()];
        let mut search = Search { found: None, always: false, tries: 0 };
        let (mut spent, mut unit) = (0, 16);
        while search.found.is_none() && (spent < FEW || spent < *left && (varies || !same(&outcomes))) {
            let mut batch = Vec::new();
            let top = changed.iter().copied().max().filter(|&c| c > 0);
            let mut favoured = 0;
            for k in (0..moments.len()).rev() {
                let favour = Some(changed[k]) == top && favoured < FAVOURED;
                favoured += usize::from(favour);
                let share = if favour { unit * FAVOUR } else { unit };
                for _ in 0..(share / length[k]).max(1) {
                    *seed += 1;
                    batch.push((k, *seed));
                    spent += length[k];
                }
            }
            unit *= 2;
            let results = self.attempt(&moments, &batch, to);
            for ((k, _), result) in batch.into_iter().zip(results) {
                search.tries += 1;
                match result.expect("every try before the first that did it")? {
                    Tried::Did(p) => {
                        search.found = Some((k, p));
                        break;
                    }
                    Tried::Parted(m) => {
                        if (m.index, &m.sim) != (parted.index, &parted.sim) {
                            changed[k] = changed[k].max(if m.index < parted.index { 1 } else { 2 });
                        }
                        // One that parts before that says nothing about this place.
                        if m.index == parted.index {
                            outcomes.push(m.sim);
                        }
                    }
                }
            }
        }
        *left = left.saturating_sub(spent);
        search.always = same(&outcomes);
        *kept = moments.into_iter().map(|p| p.into_inner().expect("a moment")).collect();
        Ok(search)
    }

    /// Makes each try of a batch, a moment and a seed, on several threads. The first in its order
    /// that does as the game did counts, however the threads run, and those after it may be left out.
    fn attempt(&self, moments: &[Mutex<Point>], batch: &[(usize, u64)], to: usize) -> Vec<Option<Attempt>> {
        let next = AtomicUsize::new(0);
        let first = AtomicUsize::new(usize::MAX);
        let results: Vec<Mutex<Option<Attempt>>> = batch.iter().map(|_| Mutex::new(None)).collect();
        // Half of them, as the game's server may be at work beside this.
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2));
        std::thread::scope(|s| {
            for _ in 0..threads.min(batch.len()) {
                s.spawn(|| {
                    // Its own copy of the moment it is at, as copying one keeps the others waiting.
                    let mut own: Option<(usize, Point)> = None;
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= batch.len() || i > first.load(Ordering::Relaxed) {
                            break;
                        }
                        let (k, seed) = batch[i];
                        if own.as_ref().is_none_or(|o| o.0 != k) {
                            own = Some((k, moments[k].lock().expect("a moment").clone()));
                        }
                        let mut p = own.as_ref().expect("a copy").1.clone();
                        p.world.seed(seed);
                        let result = self.advance_to(&mut p, to).map(|m| match m {
                            None => Tried::Did(p),
                            Some(m) => Tried::Parted(m),
                        });
                        if matches!(result, Ok(Tried::Did(_))) {
                            first.fetch_min(i, Ordering::Relaxed);
                        }
                        *results[i].lock().expect("a result") = Some(result);
                    }
                });
            }
        });
        results.into_iter().map(|r| r.into_inner().expect("a result")).collect()
    }
}

/// A run that did as the game did, or where it parted.
#[allow(clippy::large_enum_variant)]
enum Tried {
    Did(Point),
    Parted(Mismatch),
}

type Attempt = Result<Tried>;

impl Case {
    /// Runs the case on the simulator, which draws again wherever it parts from `game`, first in
    /// the tick it does so and then from ever longer before, since a draw may show only later.
    /// It tries for longer where the `runs` of the game differ from each other.
    pub fn follow(&self, data: Arc<GameData>, game: &[Event], runs: &[Vec<Event>]) -> Result<Followed> {
        let mut moves = Vec::new();
        let mut now = 0;
        for (i, step) in self.steps.iter().enumerate() {
            let Step::Wait { ticks } = step else {
                moves.push((i, now));
                continue;
            };
            for _ in 0..*ticks {
                now += 1;
                moves.push((i, now));
            }
        }
        let f = Follower { case: self, game, moves };
        let mut lead = Point { world: self.start_sim(data, None, false)?, at: 0, seen: 0 };
        // The moments to draw again from, each on the way to the next.
        let mut kept = vec![lead.clone()];
        let mut drawn: Vec<Mismatch> = Vec::new();
        let (mut left, mut seed) = (MOST, 0);
        while lead.at < f.moves.len() {
            let Some(parted) = f.advance(&mut lead)? else {
                if lead.at.is_multiple_of(EVERY) {
                    keep(&mut kept, lead.clone());
                }
                continue;
            };
            let to = lead.at;
            // The same draws again bring back the moments since the last one kept.
            lead = kept.last().expect("the start").clone();
            while lead.at + 1 < to {
                f.advance(&mut lead)?;
                kept.push(lead.clone());
            }
            // A place it already had to draw for is one of chance, too.
            let varies = differ_at(runs, &parted) || drawn.iter().any(|d| !places(d).is_disjoint(&places(&parted)));
            let Search { found, always, tries } = f.search(&mut kept, to, &parted, varies, &mut left, &mut seed)?;
            let Some((k, p)) = found else {
                // The rest of its own run shows what else is different.
                let mut events = game[..lead.seen].to_vec();
                while lead.at < f.moves.len() {
                    events.extend(f.step(&mut lead)?);
                }
                return Ok(Followed { events, stuck: Some(parted), always, tries, drawn });
            };
            // A place is parted at again after a draw that led nowhere.
            if drawn.last().is_none_or(|d| d.index != parted.index) {
                drawn.push(parted);
            }
            kept.truncate(k + 1);
            lead = p;
            kept.push(lead.clone());
        }
        Ok(Followed { events: game.to_vec(), stuck: None, always: false, tries: 0, drawn })
    }
}

/// Whether a place came out one way each time it was reached, and more than once.
fn same(outcomes: &[Option<Event>]) -> bool {
    outcomes.len() > 1 && outcomes.iter().all(|o| *o == outcomes[0])
}

/// Adds the latest moment, and lets go of those that lie close together for how long ago they are.
fn keep(kept: &mut Vec<Point>, p: Point) {
    let now = p.at;
    kept.push(p);
    let mut i = kept.len().saturating_sub(2);
    while i > 0 {
        if kept[i + 1].at - kept[i - 1].at <= (now - kept[i].at) / 2 {
            kept.remove(i);
        }
        i -= 1;
    }
}

/// How a case compares across the two sides.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    Agree,
    Disagree,
    /// The game itself runs the case in several ways, and the simulator can do all it did.
    Random,
    /// Chance is at work, and neither of the others is shown.
    Unsettled,
    /// They differ, but only once the simulator had come to something it says it does not copy.
    NotCopied,
}

pub struct Ruling {
    pub verdict: Verdict,
    /// What it rests on, in lines; empty where the sides simply agree.
    pub said: String,
    /// Whether what stands against agreement is at a random tick.
    pub at_random_tick: bool,
}

/// Judges two runs of the game and the simulator's own run of the same case; `again` runs the game
/// once more, or has no more runs to give. What the simulator never does is held against it only
/// once further runs of the game did not vary there either: two may be alike by chance.
pub fn rule(
    case: &Case,
    data: &Arc<GameData>,
    runs: [&Run; 2],
    sim: &Run,
    again: &mut dyn FnMut() -> Result<Option<Run>>,
) -> Result<Ruling> {
    let [a, b] = runs;
    let parted = compare(&a.events, &b.events);
    let first = compare(&a.events, &sim.events);
    if parted.is_none() && first.is_none() {
        return Ok(Ruling { verdict: Verdict::Agree, said: String::new(), at_random_tick: false });
    }
    let mut said = match &parted {
        Some(m) => format!(
            "the game's second run, as `sim`, against its first: {m}\n{}\n",
            differences(["run 1", "run 2"], &a.events, &b.events)
        ),
        None => format!("{}\n", first.as_ref().expect("a difference")),
    };
    let mut seen: Vec<Vec<Event>> = vec![a.events.clone()];
    if parted.is_some() {
        seen.push(b.events.clone());
    }
    // Where the simulator had to draw again, each to be seen going more than one way in the game.
    let mut drawn: Vec<Mismatch> = Vec::new();
    let mut next = 0;
    let asked = Cell::new(0);
    let mut more = || {
        if asked.get() == MORE_RUNS {
            return Ok(None);
        }
        again().inspect(|c| asked.set(asked.get() + usize::from(c.is_some())))
    };
    loop {
        // A run is followed once, before another is asked for.
        while next < seen.len() {
            let f = case.follow(data.clone(), &seen[next], &seen)?;
            let Some(m) = f.stuck else {
                next += 1;
                drawn.extend(f.drawn);
                continue;
            };
            let mut disputed = differ_at(&seen, &m);
            if !disputed {
                while !disputed && let Some(c) = more()? {
                    if seen.iter().all(|s| compare(s, &c.events).is_some()) {
                        seen.push(c.events);
                        disputed = differ_at(&seen, &m);
                    }
                }
                if disputed {
                    // It is one of chance after all, which is worth more tries.
                    continue;
                }
            }
            let alike = if f.always { ", all of which came out alike there" } else { "" };
            let runs = if disputed {
                "the game's own runs differ at this place".to_string()
            } else {
                format!("{} runs of the game are alike at this place", 2 + asked.get())
            };
            said += &format!(
                "the simulator follows a run of the game up to change {}, drawing again at {} places, \
                 and then parts from it in {} tries{alike}: {m}\n{runs}\n{}\n",
                m.index,
                f.drawn.len(),
                f.tries,
                differences(["game", "sim"], &seen[next], &f.events)
            );
            // What the game itself does in several ways may be one the tries did not come upon.
            let settled = !disputed && (f.always || seen.len() == 1);
            let verdict = if settled { against(sim, &m) } else { Verdict::Unsettled };
            return Ok(Ruling { verdict, said, at_random_tick: m.at_random_tick() });
        }
        let varied = varied(&seen);
        let open: Vec<&Mismatch> = drawn.iter().filter(|m| places(m).is_disjoint(&varied)).collect();
        if open.is_empty() {
            said +=
                &format!("chance alone: the simulator can do what each of {} runs of the game did\n", 2 + asked.get());
            return Ok(Ruling { verdict: Verdict::Random, said, at_random_tick: false });
        }
        let Some(c) = more()? else {
            // Runs that part elsewhere first leave the place open; with none, the game does not vary.
            // What the simulator's own run did may be as rare in the game, which these runs say nothing of.
            let runs = 2 + asked.get();
            let shown = seen.len() == 1 && !likely_alike(case, data, &seen[0], runs)?;
            let verdict = if shown { against(sim, open[0]) } else { Verdict::Unsettled };
            said += &format!("the simulator leaves to chance what {runs} runs of the game were not seen to:\n");
            said.extend(open.iter().map(|m| format!("{m}\n")));
            let at_random_tick = open.iter().any(|m| m.at_random_tick());
            return Ok(Ruling { verdict, said, at_random_tick });
        };
        if seen.iter().all(|s| compare(s, &c.events).is_some()) {
            seen.push(c.events);
        }
    }
}

/// Whether `runs` runs of the simulator would more likely than not all do what the game did, as it
/// draws by chance: then so many runs of the game that did are no sign that it never does otherwise.
fn likely_alike(case: &Case, data: &Arc<GameData>, game: &[Event], runs: usize) -> Result<bool> {
    const DRAWS: u64 = 100;
    let mut same = 0;
    for seed in 1..=DRAWS {
        same += u32::from(compare(game, &case.run_sim_drawing(data.clone(), Some(seed))?.events).is_none());
    }
    Ok((f64::from(same) / DRAWS as f64).powi(runs as i32) > 0.5)
}

/// What a mismatch that is not of chance shows: a fault, unless the simulator had said by then that
/// it does not copy something.
fn against(sim: &Run, m: &Mismatch) -> Verdict {
    let from = [&m.game, &m.sim].into_iter().flatten().map(|e| e.0).min();
    if sim.gaps.iter().any(|&gap| from.is_none_or(|from| gap <= from)) { Verdict::NotCopied } else { Verdict::Disagree }
}

/// The blocks a mismatch is about.
fn places(m: &Mismatch) -> BTreeSet<(i32, i32, i32)> {
    [&m.game, &m.sim].into_iter().flatten().map(|e| (e.2, e.3, e.4)).collect()
}

/// Whether some of the game's runs differ in what they did by then at the blocks of a mismatch.
fn differ_at(runs: &[Vec<Event>], m: &Mismatch) -> bool {
    let (places, by) = (places(m), [&m.game, &m.sim].into_iter().flatten().map(|e| e.0).max());
    let there = |run: &Vec<Event>| -> Vec<Event> {
        run.iter().filter(|e| Some(e.0) <= by && places.contains(&(e.2, e.3, e.4))).cloned().collect()
    };
    runs.iter()
        .skip(1)
        .any(|run| there(run) != there(&runs[0]) || compare(&runs[0], run).is_some_and(|p| p.index == m.index))
}

/// The blocks at which some two of these runs first part.
fn varied(runs: &[Vec<Event>]) -> BTreeSet<(i32, i32, i32)> {
    let pairs = runs.iter().enumerate().flat_map(|(i, a)| runs[..i].iter().map(move |b| (a, b)));
    pairs.filter_map(|(a, b)| compare(a, b)).flat_map(|m| places(&m)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{encode_nbt, game_data};
    use rdk_core::nbt::from_snbt;

    fn data() -> Arc<GameData> {
        game_data("josanism").unwrap()
    }

    fn case(setup: &[(i32, i32, i32, &str, &str)], steps: serde_json::Value) -> Case {
        let mut case: Case = serde_json::from_value(serde_json::json!({
            "name": "chance", "profile": "josanism", "setup": [], "steps": steps,
        }))
        .unwrap();
        for (x, y, z, state, tag) in setup {
            case.setup.push((*x, *y, *z, state.to_string()));
            if !tag.is_empty() {
                case.block_entities.push((*x, *y, *z, encode_nbt(&from_snbt(tag).unwrap()).unwrap()));
            }
        }
        case
    }

    /// A dispenser that sets one of three boxes, then a lamp that has nothing to do with it.
    fn boxes() -> Case {
        let held = ["yellow", "light_blue", "light_gray"].iter().enumerate();
        let held: Vec<String> =
            held.map(|(i, c)| format!(r#"{{Slot:{i}b,id:"minecraft:{c}_shulker_box",count:1}}"#)).collect();
        case(
            &[
                (0, 0, 0, "dispenser[facing=up,triggered=false]", &format!("{{Items:[{}]}}", held.join(","))),
                (1, 0, 0, "lever[face=wall,facing=east,powered=false]", ""),
                (6, 0, 0, "redstone_lamp[lit=false]", ""),
                (7, 0, 0, "lever[face=wall,facing=east,powered=false]", ""),
            ],
            serde_json::json!([
                { "do": "wait", "ticks": 5 }, { "do": "use", "at": [1, 0, 0] },
                { "do": "wait", "ticks": 10 }, { "do": "use", "at": [7, 0, 0] },
                { "do": "wait", "ticks": 10 },
            ]),
        )
    }

    /// The box that was set.
    fn set(run: &Run) -> String {
        run.events.iter().find(|e| e.6.contains("shulker_box")).expect("a box").6.clone()
    }

    /// Runs of the simulator standing for the game's: one that sets another box than the
    /// simulator's own run does, and one that sets that.
    fn runs(case: &Case) -> (Run, Run, Run) {
        let own = case.run_sim(data()).unwrap();
        let drew = |same: bool| {
            let run = |seed| case.run_sim_drawing(data(), Some(seed)).unwrap();
            (1..99).map(run).find(|r| (set(r) == set(&own)) == same).unwrap()
        };
        (drew(false), drew(true), own)
    }

    /// What the simulator does other than the game counts as a fault only up to where it says that
    /// it does not copy something.
    #[test]
    fn what_the_simulator_does_not_copy_is_no_fault_of_it() {
        let map = r#"id:"minecraft:filled_map",count:1,components:{"minecraft:map_id":7}"#;
        let grid: Vec<String> = (0..9)
            .map(|k| format!("{{Slot:{k}b,{}}}", if k == 4 { map } else { r#"id:"minecraft:paper",count:1"# }))
            .collect();
        let case = case(
            &[
                (0, 0, 0, "crafter[orientation=up_north]", &format!("{{Items:[{}]}}", grid.join(","))),
                (1, 0, 0, "lever[face=wall,facing=east,powered=false]", ""),
            ],
            serde_json::json!([
                { "do": "wait", "ticks": 5 }, { "do": "use", "at": [1, 0, 0] }, { "do": "wait", "ticks": 10 },
            ]),
        );
        let sim = case.run_sim(data()).unwrap();
        assert_eq!(sim.gaps, [9]);
        let judged = |game: &Run| rule(&case, &data(), [game, game], &sim, &mut || Ok(None)).unwrap().verdict;
        // The game, where the world has the map saved.
        let mut game = sim.clone();
        let crafting = |s: &str| (s.to_string(), s.replace("crafting=false", "crafting=true"));
        let (before, after) = crafting(&sim.events.iter().find(|e| e.6.starts_with("crafter")).unwrap().6);
        assert_ne!(before, after);
        game.events.push(Event(9, "block_tick".into(), 0, 0, 0, before, after));
        assert_eq!(judged(&game), Verdict::NotCopied);
        // What differs at the lever's click differs before the crafter fires.
        game.events.remove(0);
        assert_eq!(judged(&game), Verdict::Disagree);
    }

    #[test]
    fn two_runs_alike_by_chance_are_no_disagreement() {
        let case = boxes();
        let (game, other, own) = runs(&case);
        // The third run is like the first two again, and only the fourth shows the game draws.
        let mut asked = 0;
        let mut again = || {
            asked += 1;
            Ok(Some(if asked == 1 { game.clone() } else { other.clone() }))
        };
        let r = rule(&case, &data(), [&game, &game], &own, &mut again).unwrap();
        assert_eq!((r.verdict, asked), (Verdict::Random, 2), "{}", r.said);
        let r = rule(&case, &data(), [&own, &own], &own, &mut || panic!("no need")).unwrap();
        assert_eq!((r.verdict, r.said.as_str()), (Verdict::Agree, ""));
    }

    #[test]
    fn what_only_the_simulator_leaves_to_chance_is_a_disagreement() {
        let case = boxes();
        let (game, _, own) = runs(&case);
        let mut asked = 0;
        let mut again = || {
            asked += 1;
            Ok(Some(game.clone()))
        };
        let r = rule(&case, &data(), [&game, &game], &own, &mut again).unwrap();
        assert_eq!((r.verdict, asked), (Verdict::Disagree, MORE_RUNS), "{}", r.said);
        assert!(r.said.contains("the simulator leaves to chance what 8 runs"), "{}", r.said);
    }

    /// A difference no draw explains stands, whether the game's runs are alike before it or not.
    #[test]
    fn a_difference_after_a_draw_is_not_put_down_to_it() {
        let case = boxes();
        let (mut game, mut other, own) = runs(&case);
        for run in [&mut game, &mut other] {
            let lamp = run.events.iter_mut().find(|e| e.6 == "redstone_lamp[lit=true]").expect("a lamp");
            lamp.6 = "redstone_lamp[lit=wrong]".into();
        }
        for pair in [[&game, &game], [&game, &other]] {
            let mut asked = 0;
            let mut again = || {
                asked += 1;
                Ok(Some(game.clone()))
            };
            let r = rule(&case, &data(), pair, &own, &mut again).unwrap();
            assert_eq!((r.verdict, asked), (Verdict::Disagree, MORE_RUNS), "{}", r.said);
            assert!(r.said.contains("8 runs of the game are alike at this place"), "{}", r.said);
            let stuck = "drawing again at 1 places, and then parts from it in ";
            let lamp = "only game: tick 15 action (6, 0, 0): redstone_lamp[lit=false] -> redstone_lamp[lit=wrong]";
            assert!(r.said.contains(stuck) && r.said.contains("came out alike there"), "{}", r.said);
            assert!(r.said.contains(lamp), "{}", r.said);
        }
        // One that the game has and the simulator does not, at the very end.
        let (mut game, ..) = runs(&case);
        let mut late = game.events.last().unwrap().clone();
        late.0 = 25;
        game.events.push(late);
        let r = rule(&case, &data(), [&game, &game], &own, &mut || Ok(None)).unwrap();
        assert_eq!(r.verdict, Verdict::Disagree, "{}", r.said);
    }

    /// A dropper gives a hopper a sword or a stone, which only a comparator tells apart, ticks later.
    #[test]
    fn a_draw_that_shows_later_is_drawn_again_from_before_it() {
        let items = r#"{Items:[{Slot:0b,id:"minecraft:stone",count:1},{Slot:1b,id:"minecraft:iron_sword",count:1}]}"#;
        let case = case(
            &[
                (0, 0, 0, "dropper[facing=east,triggered=false]", items),
                (0, 1, 0, "lever[face=floor,facing=east,powered=false]", ""),
                (1, 0, 0, "hopper[enabled=true,facing=down]", ""),
                (1, -1, 0, "stone", ""),
                (2, -1, 0, "stone", ""),
                (3, -1, 0, "stone", ""),
                (2, 0, 0, "comparator[facing=west,mode=compare,powered=false]", ""),
                (3, 0, 0, "redstone_wire[east=none,north=none,power=0,south=none,west=side]", ""),
            ],
            serde_json::json!([
                { "do": "wait", "ticks": 5 }, { "do": "use", "at": [0, 1, 0] }, { "do": "wait", "ticks": 20 },
            ]),
        );
        let own = case.run_sim(data()).unwrap();
        let game = (1..99).map(|s| case.run_sim_drawing(data(), Some(s)).unwrap()).find(|r| r.events != own.events);
        let game = game.expect("another draw");
        let drop = own.events.iter().find(|e| e.6.contains("triggered=true")).unwrap().0 + 4;
        assert!(compare(&game.events, &own.events).unwrap().game.unwrap().0 > drop);
        let f = case.follow(data(), &game.events, &[]).unwrap();
        assert!(f.stuck.is_none() && f.events == game.events, "{:?}", f.stuck);
        assert_eq!(f.drawn.len(), 1);
    }

    /// A dropper throws an item at a plate it seldom reaches, and in any one tick once in about
    /// 400 times (`DefaultDispenseItemBehavior.spawnItem` draws the speed). Where the game's runs
    /// differ over that, the simulator has to find the throw.
    #[test]
    fn what_the_game_seldom_does_is_drawn_again_until_it_happens() {
        let mut setup = vec![
            (0, 2, 0, "dropper[facing=east,triggered=false]", r#"{Items:[{Slot:0b,id:"minecraft:stone",count:1}]}"#),
            (0, 3, 0, "lever[face=floor,facing=east,powered=false]", ""),
            (2, 0, 0, "oak_pressure_plate[powered=false]", ""),
        ];
        setup.extend((0..=6).flat_map(|x| (-1..=1).map(move |z| (x, -1, z, "stone", ""))));
        let steps = serde_json::json!([
            { "do": "wait", "ticks": 5 }, { "do": "use", "at": [0, 3, 0] }, { "do": "wait", "ticks": 40 },
        ]);
        let case = case(&setup, steps);
        let data = data();
        let own = case.run_sim(data.clone()).unwrap();
        // It stays there: one that bounces off again is rarer still.
        let hit = |r: &Run| r.events.last().is_some_and(|e| e.6 == "oak_pressure_plate[powered=true]");
        assert!(own.events.len() == 2, "{:?}", own.events);
        let game = (1..3000).map(|s| case.run_sim_drawing(data.clone(), Some(s)).unwrap()).find(hit).expect("a hit");
        let r = rule(&case, &data, [&own, &game], &own, &mut || panic!("no need")).unwrap();
        assert_eq!(r.verdict, Verdict::Random, "{}", r.said);
        // Eight runs without it do not show that the game never does it, as eight that all set the
        // same of three boxes show that it draws none.
        assert!(likely_alike(&case, &data, &own.events, 8).unwrap());
        let boxes = boxes();
        assert!(!likely_alike(&boxes, &data, &boxes.run_sim(data.clone()).unwrap().events, 8).unwrap());
        // Two runs may do it alike, and only the third shows the game does otherwise as well.
        let mut asked = 0;
        let mut again = || {
            asked += 1;
            Ok(Some(own.clone()))
        };
        let r = rule(&case, &data, [&game, &game], &own, &mut again).unwrap();
        assert_eq!((r.verdict, asked), (Verdict::Random, 1), "{}", r.said);
    }

    /// What the game does in one of its runs only is neither shown to be chance nor to be wrong
    /// while the simulator never does it, and the report says so.
    #[test]
    fn what_the_games_own_runs_differ_in_stays_unsettled() {
        let case = boxes();
        let (game, _, own) = runs(&case);
        let mut other = game.clone();
        let lamp = other.events.iter_mut().find(|e| e.6 == "redstone_lamp[lit=true]").expect("a lamp");
        lamp.6 = "redstone_lamp[lit=wrong]".into();
        let r = rule(&case, &data(), [&game, &other], &own, &mut || panic!("no need")).unwrap();
        assert_eq!(r.verdict, Verdict::Unsettled, "{}", r.said);
        assert!(r.said.contains("the game's own runs differ at this place"), "{}", r.said);
    }
}

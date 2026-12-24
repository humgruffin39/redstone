//! Tells a real disagreement from one of chance.
//!
//! Where the simulator differs from a run of the game, it draws again until it does what the game
//! did ([`Case::follow`]); a difference that no draw explains is a fault. What only the simulator
//! leaves to chance is a fault too, so the game must also vary at the same place ([`rule`]).

use crate::report::differences;
use crate::{Case, Event, Mismatch, Run, SimWorld, Step, compare};
use anyhow::Result;
use rdk_bench::{ORIGIN, event_of};
use rdk_core::data::GameData;
use std::cell::Cell;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// More runs of the game that may be asked for. Two equally likely outcomes match in all of them
/// once in 64 times.
const MORE_RUNS: usize = 6;
/// The moves spent on drawing again at a place that shows no sign of chance.
const FEW: usize = 2_000;
/// The moves for all places that vary, for one run of the game: a thrown item may arrive in a given
/// tick only once in hundreds of times.
const MOST: usize = 200_000;
/// The moments that get [`FAVOUR`] times as many moves as the others: the latest from which a draw
/// changed the result at the place, or changed anything as long as none did that.
const FAVOURED: usize = 3;
const FAVOUR: usize = 32;

/// Moves between the moments kept, since copying a big machine takes longer than running a tick.
const EVERY: usize = 16;

pub struct Followed {
    /// The game's trace as far as the simulator could follow, then its own.
    pub events: Vec<Event>,
    /// Where it could follow no further.
    pub stuck: Option<Mismatch>,
    /// Whether every try did the same at that place.
    pub always: bool,
    /// Failed tries at that place.
    pub tries: usize,
    /// The places where it differed from the game until it drew again.
    pub drawn: Vec<Mismatch>,
}

/// A run between two moves; a move is one tick or one step of the case.
#[derive(Clone)]
struct Point {
    world: SimWorld,
    at: usize,
    /// Changes made so far, all equal to the game's.
    seen: usize,
}

struct Search {
    /// The index of the moment drawn from, and the run that matched the game.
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

    /// Makes the next move, and returns where it differs from the game, if it does.
    fn advance(&self, p: &mut Point) -> Result<Option<Mismatch>> {
        let made = self.step(p)?;
        let rest = &self.game[p.seen..];
        let same = made.iter().zip(rest).take_while(|(a, b)| a == b).count();
        let index = p.seen + same;
        // The game may do more in this tick, unless a step comes next, which acts in the same tick.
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

    fn advance_to(&self, p: &mut Point, to: usize) -> Result<Option<Mismatch>> {
        while p.at < to {
            if let Some(m) = self.advance(p)? {
                return Ok(Some(m));
            }
        }
        Ok(None)
    }

    /// Draws again from the moments `kept` until a run matches the game up to move `to`. Only a
    /// place that varies may use up all the moves `left`.
    fn search(
        &self,
        kept: &mut Vec<Point>,
        to: usize,
        parted: &Mismatch,
        varies: bool,
        left: &mut usize,
        seed: &mut u64,
    ) -> Result<Search> {
        // A `Point` is `Send` but not `Sync`.
        let moments: Vec<Mutex<Point>> = std::mem::take(kept).into_iter().map(Mutex::new).collect();
        let length: Vec<usize> = moments.iter().map(|p| to - p.lock().expect("a moment").at).collect();
        // What a draw from each has changed so far: 0 nothing, 1 something before the place, 2 the
        // place itself.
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
                        // A run that differs earlier says nothing about this place.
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

    /// The first match in the order of the batch counts, whatever the threads do; tries after it
    /// may be skipped.
    fn attempt(&self, moments: &[Mutex<Point>], batch: &[(usize, u64)], to: usize) -> Vec<Option<Attempt>> {
        let next = AtomicUsize::new(0);
        let first = AtomicUsize::new(usize::MAX);
        let results: Vec<Mutex<Option<Attempt>>> = batch.iter().map(|_| Mutex::new(None)).collect();
        // Half of them, since the game's server may be running too.
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2));
        std::thread::scope(|s| {
            for _ in 0..threads.min(batch.len()) {
                s.spawn(|| {
                    // Each thread keeps a copy, since copying from the shared moment blocks the
                    // others.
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

#[allow(clippy::large_enum_variant)]
enum Tried {
    Did(Point),
    Parted(Mismatch),
}

type Attempt = Result<Tried>;

impl Case {
    /// Draws again wherever the simulator differs from `game`, first in the same tick and then from
    /// ever earlier moments, since a draw may show its effect later. It tries longer where `runs`
    /// differ from each other.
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
        // In order, each on the way to the next.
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
            // The same draws repeat the moves since the last moment kept.
            lead = kept.last().expect("the start").clone();
            while lead.at + 1 < to {
                f.advance(&mut lead)?;
                kept.push(lead.clone());
            }
            // A place that already needed a draw is one of chance too.
            let varies = differ_at(runs, &parted) || drawn.iter().any(|d| !places(d).is_disjoint(&places(&parted)));
            let Search { found, always, tries } = f.search(&mut kept, to, &parted, varies, &mut left, &mut seed)?;
            let Some((k, p)) = found else {
                // The rest of its own run shows the other differences.
                let mut events = game[..lead.seen].to_vec();
                while lead.at < f.moves.len() {
                    events.extend(f.step(&mut lead)?);
                }
                return Ok(Followed { events, stuck: Some(parted), always, tries, drawn });
            };
            // The same place can come up again after a draw that led nowhere.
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

fn same(outcomes: &[Option<Event>]) -> bool {
    outcomes.len() > 1 && outcomes.iter().all(|o| *o == outcomes[0])
}

/// Adds the latest moment, and thins out the older ones the further back they are.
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    Agree,
    Disagree,
    /// The game's own runs differ, and the simulator can do what each of them did.
    Random,
    /// Chance plays a part, and neither agreement nor disagreement is proven.
    Unsettled,
    /// They differ, but only after the simulator reached something it reports as not copied.
    NotCopied,
}

pub struct Ruling {
    pub verdict: Verdict,
    /// The reasons; empty where the sides simply agree.
    pub said: String,
    /// Whether the difference is at a random tick.
    pub at_random_tick: bool,
}

/// Judges two runs of the game and the simulator's own run. `again` runs the game once more, or
/// returns `None`. A difference counts as a fault only once further runs of the game did not vary
/// there, since two may be alike by chance.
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
    // Where the simulator had to draw again; the game must be seen to vary at each.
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
                    // It varies after all, which is worth more tries.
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
            // The tries may have missed something that the game does only sometimes.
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
            // Only if the game never varied is this a fault, and not if the simulator would rarely
            // vary either.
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

/// Whether `runs` runs of the simulator would more likely than not all do the same as `game`. Then
/// that many equal runs of the game do not prove that it never varies.
fn likely_alike(case: &Case, data: &Arc<GameData>, game: &[Event], runs: usize) -> Result<bool> {
    const DRAWS: u64 = 100;
    let mut same = 0;
    for seed in 1..=DRAWS {
        same += u32::from(compare(game, &case.run_sim_drawing(data.clone(), Some(seed))?.events).is_none());
    }
    Ok((f64::from(same) / DRAWS as f64).powi(runs as i32) > 0.5)
}

/// A fault, unless the simulator had already reached something that it does not copy.
fn against(sim: &Run, m: &Mismatch) -> Verdict {
    let from = [&m.game, &m.sim].into_iter().flatten().map(|e| e.0).min();
    if sim.gaps.iter().any(|&gap| from.is_none_or(|from| gap <= from)) { Verdict::NotCopied } else { Verdict::Disagree }
}

fn places(m: &Mismatch) -> BTreeSet<(i32, i32, i32)> {
    [&m.game, &m.sim].into_iter().flatten().map(|e| (e.2, e.3, e.4)).collect()
}

/// Whether the game's runs differ at the blocks of a mismatch up to its tick.
fn differ_at(runs: &[Vec<Event>], m: &Mismatch) -> bool {
    let (places, by) = (places(m), [&m.game, &m.sim].into_iter().flatten().map(|e| e.0).max());
    let there = |run: &Vec<Event>| -> Vec<Event> {
        run.iter().filter(|e| Some(e.0) <= by && places.contains(&(e.2, e.3, e.4))).cloned().collect()
    };
    runs.iter()
        .skip(1)
        .any(|run| there(run) != there(&runs[0]) || compare(&runs[0], run).is_some_and(|p| p.index == m.index))
}

/// The blocks where any two runs first differ.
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

    /// A dispenser places one of three boxes; the lamp that follows is unrelated.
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

    fn set(run: &Run) -> String {
        run.events.iter().find(|e| e.6.contains("shulker_box")).expect("a box").6.clone()
    }

    /// Simulated runs that stand in for the game's: one with another box than the simulator's own
    /// run, one with the same, and that run.
    fn runs(case: &Case) -> (Run, Run, Run) {
        let own = case.run_sim(data()).unwrap();
        let drew = |same: bool| {
            let run = |seed| case.run_sim_drawing(data(), Some(seed)).unwrap();
            (1..99).map(run).find(|r| (set(r) == set(&own)) == same).unwrap()
        };
        (drew(false), drew(true), own)
    }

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
        // The game crafts, since its world has the map saved.
        let mut game = sim.clone();
        let crafting = |s: &str| (s.to_string(), s.replace("crafting=false", "crafting=true"));
        let (before, after) = crafting(&sim.events.iter().find(|e| e.6.starts_with("crafter")).unwrap().6);
        assert_ne!(before, after);
        game.events.push(Event(9, "block_tick".into(), 0, 0, 0, before, after));
        assert_eq!(judged(&game), Verdict::NotCopied);
        // The difference at the lever's click comes before the crafter fires.
        game.events.remove(0);
        assert_eq!(judged(&game), Verdict::Disagree);
    }

    #[test]
    fn two_runs_alike_by_chance_are_no_disagreement() {
        let case = boxes();
        let (game, other, own) = runs(&case);
        // The third run equals the first two again, and only the fourth shows that the game draws.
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
        // A change that only the game has, at the very end.
        let (mut game, ..) = runs(&case);
        let mut late = game.events.last().unwrap().clone();
        late.0 = 25;
        game.events.push(late);
        let r = rule(&case, &data(), [&game, &game], &own, &mut || Ok(None)).unwrap();
        assert_eq!(r.verdict, Verdict::Disagree, "{}", r.said);
    }

    /// The hopper gets a sword or a stone, and only the comparator tells them apart, ticks later.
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

    /// The item rarely reaches the plate, in a given tick about once in 400 runs
    /// (`DefaultDispenseItemBehavior.spawnItem` draws the speed).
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
        // It stays there, since bouncing off again is rarer still.
        let hit = |r: &Run| r.events.last().is_some_and(|e| e.6 == "oak_pressure_plate[powered=true]");
        assert!(own.events.len() == 2, "{:?}", own.events);
        let game = (1..3000).map(|s| case.run_sim_drawing(data.clone(), Some(s)).unwrap()).find(hit).expect("a hit");
        let r = rule(&case, &data, [&own, &game], &own, &mut || panic!("no need")).unwrap();
        assert_eq!(r.verdict, Verdict::Random, "{}", r.said);
        // Eight runs without a hit do not prove that the game never hits, but eight equal boxes out
        // of three do prove that it does not draw.
        assert!(likely_alike(&case, &data, &own.events, 8).unwrap());
        let boxes = boxes();
        assert!(!likely_alike(&boxes, &data, &boxes.run_sim(data.clone()).unwrap().events, 8).unwrap());
        // Two runs may both hit, and only the third shows that the game varies.
        let mut asked = 0;
        let mut again = || {
            asked += 1;
            Ok(Some(own.clone()))
        };
        let r = rule(&case, &data, [&game, &game], &own, &mut again).unwrap();
        assert_eq!((r.verdict, asked), (Verdict::Random, 1), "{}", r.said);
    }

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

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
use std::collections::BTreeSet;
use std::sync::Arc;

/// How many more runs of the game may be asked for: two outcomes as likely as each other all come
/// out alike once in 64 times.
const MORE_RUNS: usize = 6;
/// Draws tried from the tick before the traces part; from `n` ticks before, `1 / n` of it.
const TRIES: usize = 512;
/// The share of [`TRIES`] after which a place that never came out differently is given up.
const FIRST: usize = 16;
/// The fewest draws tried from any moment.
const FEWEST: usize = 4;

/// Moves between the moments kept, since a big machine takes longer to copy than to run a tick.
const EVERY: usize = 16;

/// Where the simulator got with drawing again.
pub struct Followed {
    /// The simulator's trace: the game's as far as it could follow, then its own.
    pub events: Vec<Event>,
    /// Where it could follow no further.
    pub stuck: Option<Mismatch>,
    /// Whether it did the same at that place whatever it drew.
    pub always: bool,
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
}

impl Case {
    /// Runs the case on the simulator, which draws again wherever it parts from `game`, first in
    /// the tick it does so and then from ever longer before, since a draw may show only later.
    pub fn follow(&self, data: Arc<GameData>, game: &[Event]) -> Result<Followed> {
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
        let mut seed = 0;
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
            let mut outcomes = vec![parted.sim.clone()];
            let mut found = None;
            'search: for (from, tries) in [(0, TRIES / FIRST), (TRIES / FIRST, TRIES)] {
                for (k, start) in kept.iter().enumerate().rev() {
                    let share = |n: usize| (n / (to - start.at)).max(if n == 0 { 0 } else { FEWEST });
                    for _ in share(from)..share(tries) {
                        seed += 1;
                        let mut p = start.clone();
                        p.world.seed(seed);
                        match f.advance_to(&mut p, to)? {
                            None => {
                                found = Some((k, p));
                                break 'search;
                            }
                            Some(m) if m.index == parted.index => outcomes.push(m.sim),
                            // Parted before that, which says nothing about this place.
                            Some(_) => {}
                        }
                    }
                }
                if same(&outcomes) {
                    break;
                }
            }
            let Some((k, p)) = found else {
                // The rest of its own run shows what else is different.
                let mut events = game[..lead.seen].to_vec();
                while lead.at < f.moves.len() {
                    events.extend(f.step(&mut lead)?);
                }
                return Ok(Followed { events, stuck: Some(parted), always: same(&outcomes), drawn });
            };
            // A place is parted at again after a draw that led nowhere.
            if drawn.last().is_none_or(|d| d.index != parted.index) {
                drawn.push(parted);
            }
            kept.truncate(k + 1);
            lead = p;
            kept.push(lead.clone());
        }
        Ok(Followed { events: game.to_vec(), stuck: None, always: false, drawn })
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
}

pub struct Ruling {
    pub verdict: Verdict,
    /// What it rests on, in lines; empty where the sides simply agree.
    pub said: String,
    /// Whether what stands against agreement is at a random tick.
    pub at_random_tick: bool,
}

/// Judges two runs of the game and the simulator's own run of the same case; `again` runs the game
/// once more.
pub fn rule(
    case: &Case,
    data: &Arc<GameData>,
    runs: [&Run; 2],
    sim: &Run,
    again: &mut dyn FnMut() -> Result<Run>,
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
    let mut count = 2;
    loop {
        // A run is followed once, before another is asked for.
        while next < seen.len() {
            let f = case.follow(data.clone(), &seen[next])?;
            next += 1;
            drawn.extend(f.drawn.iter().cloned());
            let Some(m) = f.stuck else { continue };
            let whatever = if f.always { ", whatever it draws" } else { "" };
            said += &format!(
                "the simulator follows a run of the game up to change {}, drawing again at {} places, \
                 and then parts from it{whatever}: {m}\n{}\n",
                m.index,
                f.drawn.len(),
                differences(["game", "sim"], &seen[next - 1], &f.events)
            );
            let verdict = if f.always || seen.len() == 1 { Verdict::Disagree } else { Verdict::Unsettled };
            return Ok(Ruling { verdict, said, at_random_tick: m.at_random_tick() });
        }
        let varied = varied(&seen);
        let open: Vec<&Mismatch> = drawn.iter().filter(|m| places(m).is_disjoint(&varied)).collect();
        if open.is_empty() {
            said += &format!("chance alone: the simulator can do what each of {count} runs of the game did\n");
            return Ok(Ruling { verdict: Verdict::Random, said, at_random_tick: false });
        }
        if count == 2 + MORE_RUNS {
            // Runs that part elsewhere first leave the place open; with none, the game does not vary.
            let verdict = if seen.len() == 1 { Verdict::Disagree } else { Verdict::Unsettled };
            said += &format!("the simulator leaves to chance what {count} runs of the game were not seen to:\n");
            said.extend(open.iter().map(|m| format!("{m}\n")));
            let at_random_tick = open.iter().any(|m| m.at_random_tick());
            return Ok(Ruling { verdict, said, at_random_tick });
        }
        let c = again()?;
        count += 1;
        if seen.iter().all(|s| compare(s, &c.events).is_some()) {
            seen.push(c.events);
        }
    }
}

/// The blocks a mismatch is about.
fn places(m: &Mismatch) -> BTreeSet<(i32, i32, i32)> {
    [&m.game, &m.sim].into_iter().flatten().map(|e| (e.2, e.3, e.4)).collect()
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

    #[test]
    fn two_runs_alike_by_chance_are_no_disagreement() {
        let case = boxes();
        let (game, other, own) = runs(&case);
        // The third run is like the first two again, and only the fourth shows the game draws.
        let mut asked = 0;
        let mut again = || {
            asked += 1;
            Ok(if asked == 1 { game.clone() } else { other.clone() })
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
            Ok(game.clone())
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
            let r = rule(&case, &data(), pair, &own, &mut || panic!("no need")).unwrap();
            assert_eq!(r.verdict, Verdict::Disagree, "{}", r.said);
            let stuck = "drawing again at 1 places, and then parts from it, whatever it draws";
            let lamp = "only game: tick 15 action (6, 0, 0): redstone_lamp[lit=false] -> redstone_lamp[lit=wrong]";
            assert!(r.said.contains(stuck) && r.said.contains(lamp), "{}", r.said);
        }
        // One that the game has and the simulator does not, at the very end.
        let (mut game, ..) = runs(&case);
        let mut late = game.events.last().unwrap().clone();
        late.0 = 25;
        game.events.push(late);
        let r = rule(&case, &data(), [&game, &game], &own, &mut || panic!("no need")).unwrap();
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
        let f = case.follow(data(), &game.events).unwrap();
        assert!(f.stuck.is_none() && f.events == game.events, "{:?}", f.stuck);
        assert_eq!(f.drawn.len(), 1);
    }
}

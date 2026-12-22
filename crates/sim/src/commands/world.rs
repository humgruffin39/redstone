//! `/time`, `/weather`, `/difficulty`, `/gamerule`, `/random`, `/worldborder` and `/forceload`.

use super::args::{ArgType, Value};
use super::entities::Tracker;
use super::reader::{CommandError, Parsed};
use super::tree::{Context, NodeId, Tree};
use crate::Sim;
use crate::dimension::Dimension;
use crate::settings::{GAME_RULES, Rule};
use crate::time::WorldClock;
use crate::weather::Forecast;

/// The largest size and distance of `/worldborder` (`5.999997E7F`), and the farthest centre.
const BORDER_MOST: f64 = 5.999997e7f32 as f64;
const CENTRE_MOST: f64 = 2.9999984e7;

/// `Timelines`: how long each goes round, if it does. All follow the overworld's clock.
const TIMELINES: &[(&str, Option<i64>)] = &[
    ("minecraft:day", Some(24000)),
    ("minecraft:moon", Some(24000 * 8)),
    ("minecraft:villager_schedule", Some(24000)),
    ("minecraft:early_game", None),
];

/// `ClockTimeMarkers`, by the tick of the day.
const TIME_MARKERS: &[(&str, i64)] = &[
    ("minecraft:day", 1000),
    ("minecraft:noon", 6000),
    ("minecraft:night", 13000),
    ("minecraft:midnight", 18000),
    ("minecraft:wake_up_from_sleep", 0),
    ("minecraft:roll_village_siege", 18000),
];

/// `ForceLoadCommand.MAX_CHUNK_LIMIT`.
const MOST_CHUNKS: i64 = 256;

pub(super) fn register(t: &mut Tree) {
    let time = t.command("time", 2);
    clock_nodes(t, time);
    let query = t.literal(time, "query");
    let game_time = t.literal(query, "gametime");
    t.runs(game_time, |sim, _| Ok(wrap_time(sim.time as i64)));
    let of = t.literal(time, "of");
    let is_clock = |_: &Sim, id: &str| WorldClock::by_id(id).is_some();
    let clock = t.argument(of, "clock", ArgType::Resource("world_clock", is_clock));
    clock_nodes(t, clock);

    let weather = t.command("weather", 2);
    for (name, forecast) in [("clear", Forecast::Clear), ("rain", Forecast::Rain), ("thunder", Forecast::Thunder)] {
        let kind = t.literal(weather, name);
        t.runs(kind, move |sim, c| {
            sim.chance(c.source.noted_at, format!("how long `weather {name}` lasts is drawn by chance"));
            Ok(sim.set_weather(forecast, None))
        });
        let duration = t.argument(kind, "duration", ArgType::Time { min: 1 });
        t.runs(duration, move |sim, c| Ok(sim.set_weather(forecast, Some(c.int("duration")))));
    }

    let difficulty = t.command("difficulty", 2);
    t.runs(difficulty, |sim, _| Ok(sim.difficulty_id()));
    for name in ["peaceful", "easy", "normal", "hard"] {
        let node = t.literal(difficulty, name);
        t.runs(node, move |sim, _| {
            if sim.difficulty() == name {
                return Err(CommandError::failed(format!("commands.difficulty.failure: {name}")));
            }
            sim.set_difficulty(name);
            Ok(0)
        });
    }

    let rules = t.command("gamerule", 2);
    for &(id, rule) in GAME_RULES {
        for name in [id.to_string(), format!("minecraft:{id}")] {
            let node = t.literal(rules, &name);
            t.only_if(node, move |sim| crate::settings::available(sim, id));
            t.runs(node, move |sim, _| Ok(sim.rule_value(id, rule)));
            let kind = match rule {
                Rule::On(_) => ArgType::Bool,
                Rule::Number { min, max, .. } => ArgType::Int { min, max },
            };
            let value = t.argument(node, "value", kind);
            t.runs(value, move |sim, c| {
                let value = match c.arg("value") {
                    Some(Value::Bool(on)) => *on as i32,
                    _ => c.int("value"),
                };
                if sim.rule_value(id, rule) == value {
                    return Err(CommandError::failed(format!("commands.gamerule.not_set: {id} {value}")));
                }
                if !sim.set_game_rule(id, rule, value) {
                    sim.note(c.source.noted_at, format!("the simulator does not follow the game rule {id}"));
                }
                Ok(value)
            });
        }
    }

    register_random(t);
    register_border(t);
    register_forceload(t);
}

/// `TimeCommand.addClockNodes`: for the clock named, or the dimension's own.
fn clock_nodes(t: &mut Tree, node: NodeId) {
    let set = t.literal(node, "set");
    let time = t.argument(set, "time", ArgType::Time { min: 0 });
    t.runs(time, |sim, c| {
        let (clock, to) = (clock_of(sim, c)?, c.int("time"));
        if sim.world_clock(clock).total_ticks == to as i64 {
            return Err(CommandError::failed(format!("commands.time.set.already_at_time: {} {to}", clock.id())));
        }
        sim.move_clock(clock, to as i64);
        Ok(to)
    });
    let marker = t.argument(set, "timemarker", ArgType::Id);
    t.runs(marker, |sim, c| {
        let (clock, name) = (clock_of(sim, c)?, c.text("timemarker"));
        let found = TIME_MARKERS.iter().find(|m| m.0 == name && clock == WorldClock::Overworld);
        let Some(&(_, at)) = found else {
            let why = format!("commands.time.no_time_marker_found: {name} {}", clock.id());
            return Err(CommandError::failed(why));
        };
        // `ClockTimeMarker.resolveTimeToMoveTo`: always on to the next.
        let now = sim.world_clock(clock).total_ticks;
        let left = at - now % 24000;
        if left == 0 {
            let why = format!("commands.time.set.already_at_time_marker: {} {name}", clock.id());
            return Err(CommandError::failed(why));
        }
        sim.move_clock(clock, now + if left > 0 { left } else { left + 24000 });
        Ok(wrap_time(sim.world_clock(clock).total_ticks))
    });

    let add = t.literal(node, "add");
    let time = t.argument(add, "time", ArgType::Time { min: i32::MIN });
    t.runs(time, |sim, c| {
        let clock = clock_of(sim, c)?;
        let by = c.int("time") as i64;
        sim.modify_clock(clock, |k| k.total_ticks = (k.total_ticks + by).max(0));
        Ok(wrap_time(sim.world_clock(clock).total_ticks))
    });

    for (name, paused, error) in
        [("pause", true, "already_paused"), ("resume", false, "already_running")]
    {
        let node = t.literal(node, name);
        t.runs(node, move |sim, c| {
            let clock = clock_of(sim, c)?;
            if sim.world_clock(clock).paused == paused {
                return Err(CommandError::failed(format!("commands.time.pause.{error}: {}", clock.id())));
            }
            sim.modify_clock(clock, |k| k.paused = paused);
            Ok(1)
        });
    }

    let rate = t.literal(node, "rate");
    let rate = t.argument(rate, "rate", ArgType::Float { min: 1.0e-5, max: 1000.0 });
    t.runs(rate, |sim, c| {
        let (clock, rate) = (clock_of(sim, c)?, c.double("rate") as f32);
        if sim.world_clock(clock).rate == rate {
            return Err(CommandError::failed(format!("commands.time.rate.already_same: {} {rate}", clock.id())));
        }
        sim.modify_clock(clock, |k| k.rate = rate);
        Ok(1)
    });

    let query = t.literal(node, "query");
    let time = t.literal(query, "time");
    t.runs(time, |sim, c| {
        let clock = clock_of(sim, c)?;
        Ok(wrap_time(sim.world_clock(clock).total_ticks))
    });
    let is_timeline = |_: &Sim, id: &str| TIMELINES.iter().any(|t| t.0 == id);
    let timeline = t.argument(query, "timeline", ArgType::Resource("timeline", is_timeline));
    t.runs(timeline, |sim, c| timeline_ticks(sim, c, |now, period| period.map_or(now, |p| now % p)));
    let repetition = t.literal(timeline, "repetition");
    t.runs(repetition, |sim, c| timeline_ticks(sim, c, |now, period| period.map_or(0, |p| (now / p) as i32 as i64)));
}

/// `queryTimelineTicks` and `queryTimelineRepetitions`.
fn timeline_ticks(sim: &mut Sim, c: &Context, of: fn(i64, Option<i64>) -> i64) -> Parsed<i32> {
    let (clock, name) = (clock_of(sim, c)?, c.text("timeline"));
    let period = TIMELINES.iter().find(|t| t.0 == name).and_then(|t| t.1);
    if clock != WorldClock::Overworld {
        let why = format!("commands.time.wrong_timeline_for_clock: {name} {}", clock.id());
        return Err(CommandError::failed(why));
    }
    Ok(wrap_time(of(sim.world_clock(clock).total_ticks, period)))
}

/// `TimeCommand.wrapTime`.
fn wrap_time(ticks: i64) -> i32 {
    (ticks % i32::MAX as i64) as i32
}

/// The clock named, or `getDefaultClock`.
fn clock_of(sim: &Sim, c: &Context) -> Parsed<WorldClock> {
    if let Some(clock) = WorldClock::by_id(c.text("clock")) {
        return Ok(clock);
    }
    match sim.rules.dimension {
        Dimension::Overworld => Ok(WorldClock::Overworld),
        Dimension::TheEnd => Ok(WorldClock::TheEnd),
        Dimension::TheNether => {
            Err(CommandError::failed("commands.time.no_default_clock: minecraft:the_nether"))
        }
    }
}

/// `RandomCommand`.
fn register_random(t: &mut Tree) {
    let random = t.command("random", 0);
    for name in ["value", "roll"] {
        let node = t.literal(random, name);
        let range = t.argument(node, "range", ArgType::IntRange);
        t.runs(range, sample);
        let sequence = t.argument(range, "sequence", ArgType::Id);
        t.requires(sequence, 2);
        t.runs(sequence, sample);
    }
    let reset = t.literal(random, "reset");
    t.requires(reset, 2);
    let all = t.literal(reset, "*");
    t.runs(all, |sim, _| Ok(std::mem::take(&mut sim.loot).len() as i32));
    let one = t.argument(reset, "sequence", ArgType::Id);
    t.runs(one, reset_sequence);
    for (node, all) in [(all, true), (one, false)] {
        let seed = t.argument(node, "seed", ArgType::Int { min: i32::MIN, max: i32::MAX });
        let world = t.argument(seed, "includeWorldSeed", ArgType::Bool);
        let id = t.argument(world, "includeSequenceId", ArgType::Bool);
        for node in [seed, world, id] {
            t.runs(node, move |sim, c| {
                if !all {
                    return reset_sequence(sim, c);
                }
                sim.sequence_seeds = seeds(sim, c);
                Ok(std::mem::take(&mut sim.loot).len() as i32)
            });
        }
    }
}

/// The salt, and whether the world's seed and the sequence's id go in, which they do unless told.
fn seeds(sim: &Sim, c: &Context) -> (i32, bool, bool) {
    if c.arg("seed").is_none() {
        return sim.sequence_seeds;
    }
    let on = |name: &str| !matches!(c.arg(name), Some(Value::Bool(false)));
    (c.int("seed"), on("includeWorldSeed"), on("includeSequenceId"))
}

fn reset_sequence(sim: &mut Sim, c: &Context) -> Parsed<i32> {
    let made = sim.new_sequence(c.text("sequence"), seeds(sim, c));
    sim.loot.insert(c.text("sequence").to_string(), made);
    Ok(1)
}

/// `RandomCommand.randomSample`.
fn sample(sim: &mut Sim, c: &Context) -> Parsed<i32> {
    let Some(Value::IntRange(range)) = c.arg("range") else { return Err(CommandError::unsupported("range")) };
    let (min, max) = (range.min.unwrap_or(i32::MIN), range.max.unwrap_or(i32::MAX));
    let span = max as i64 - min as i64;
    if span == 0 {
        return Err(CommandError::failed("commands.random.error.range_too_small"));
    }
    if span >= i32::MAX as i64 {
        return Err(CommandError::failed("commands.random.error.range_too_large"));
    }
    sim.chance(c.source.noted_at, format!("what `random` gives from {min} to {max} is drawn by chance"));
    let bound = (span + 1) as i32;
    let drawn = match c.arg("sequence") {
        Some(Value::Text(id)) => sim.loot_random(id).next_int(bound),
        _ => sim.random.next_int(bound),
    };
    Ok(drawn + min)
}

/// `WorldBorderCommand`.
fn register_border(t: &mut Tree) {
    let border = t.command("worldborder", 2);
    for (name, adds) in [("add", true), ("set", false)] {
        let node = t.literal(border, name);
        let distance = t.argument(node, "distance", ArgType::DoubleIn { min: -BORDER_MOST, max: BORDER_MOST });
        let time = t.argument(distance, "time", ArgType::Time { min: 0 });
        for (node, timed) in [(distance, false), (time, true)] {
            t.runs(node, move |sim, c| {
                let b = sim.world_border_mut();
                let (now, wanted) = (b.size(), c.double("distance"));
                let to = if adds { now + wanted } else { wanted };
                let more = if adds { b.lerp_time() } else { 0 };
                let ticks = if timed { c.int("time") as i64 + more } else { 0 };
                let why = if now == to {
                    "commands.worldborder.set.failed.nochange"
                } else if to < 1.0 {
                    "commands.worldborder.set.failed.small"
                } else if to > BORDER_MOST {
                    "commands.worldborder.set.failed.big: 59999968"
                } else {
                    match ticks {
                        0 => b.set_size(to),
                        _ => b.lerp_size_between(now, to, ticks),
                    }
                    return Ok((to - now) as i32);
                };
                Err(CommandError::failed(why))
            });
        }
    }

    let centre = t.literal(border, "center");
    let pos = t.argument(centre, "pos", ArgType::Vec2);
    t.runs(pos, |sim, c| {
        let [x, z] = flat(sim, c, "pos").map(|v| v as f32 as f64);
        let b = sim.world_border_mut();
        if b.center() == (x, z) {
            return Err(CommandError::failed("commands.worldborder.center.failed"));
        }
        if x.abs() > CENTRE_MOST || z.abs() > CENTRE_MOST {
            return Err(CommandError::failed("commands.worldborder.set.failed.far: 29999984"));
        }
        b.set_center(x, z);
        Ok(0)
    });

    let damage = t.literal(border, "damage");
    for (name, argument) in [("amount", "damagePerBlock"), ("buffer", "distance")] {
        let node = t.literal(damage, name);
        let value = t.argument(node, argument, ArgType::Float { min: 0.0, max: f32::MAX });
        t.runs(value, move |sim, c| {
            let (b, to) = (sim.world_border_mut(), c.double(argument));
            let at = if name == "amount" { &mut b.damage_per_block } else { &mut b.safe_zone };
            if std::mem::replace(at, to) == to {
                return Err(CommandError::failed(format!("commands.worldborder.damage.{name}.failed")));
            }
            Ok(to as i32)
        });
    }

    let get = t.literal(border, "get");
    t.runs(get, |sim, _| Ok((sim.world_border().size() + 0.5).floor() as i32));

    let warning = t.literal(border, "warning");
    for (name, kind) in [("distance", ArgType::Int { min: 0, max: i32::MAX }), ("time", ArgType::Time { min: 0 })] {
        let node = t.literal(warning, name);
        let value = t.argument(node, name, kind);
        t.runs(value, move |sim, c| {
            let (b, to) = (sim.world_border_mut(), c.int(name));
            let at = if name == "time" { &mut b.warning_time } else { &mut b.warning_blocks };
            if std::mem::replace(at, to) == to {
                return Err(CommandError::failed(format!("commands.worldborder.warning.{name}.failed")));
            }
            Ok(to)
        });
    }
}

/// `Vec2Argument.getVec2` as doubles.
pub(super) fn flat(sim: &Sim, c: &Context, name: &str) -> [f64; 2] {
    match c.arg(name) {
        Some(Value::Coordinates(at)) => {
            let [x, _, z] = at.position(sim, &c.source);
            [x, z]
        }
        _ => [0.0; 2],
    }
}

/// `ForceLoadCommand`. The simulator runs every chunk, so only the list changes.
fn register_forceload(t: &mut Tree) {
    let force = t.command("forceload", 2);
    for (name, adds) in [("add", true), ("remove", false)] {
        let node = t.literal(force, name);
        if !adds {
            let all = t.literal(node, "all");
            t.runs(all, |sim, _| {
                for chunk in sim.forced_chunks() {
                    sim.set_chunk_forced(chunk, false);
                }
                Ok(0)
            });
        }
        let from = t.argument(node, "from", ArgType::Column);
        let to = t.argument(from, "to", ArgType::Column);
        for (node, end) in [(from, "from"), (to, "to")] {
            t.runs(node, move |sim, c| change_force_load(sim, c, end, adds));
        }
    }
    let query = t.literal(force, "query");
    t.runs(query, |sim, _| Ok(sim.forced_chunks().len() as i32));
    let pos = t.argument(query, "pos", ArgType::Column);
    t.runs(pos, |sim, c| {
        let [x, z] = flat(sim, c, "pos").map(|v| v.floor() as i32 >> 4);
        if sim.forced_chunks().contains(&(x, z)) {
            return Ok(1);
        }
        Err(CommandError::failed(format!("commands.forceload.query.failure: [{x}, {z}]")))
    });
}

/// `ForceLoadCommand.changeForceLoad`.
fn change_force_load(sim: &mut Sim, c: &Context, end: &str, add: bool) -> Parsed<i32> {
    let (a, b) = (flat(sim, c, "from").map(|v| v.floor() as i32), flat(sim, c, end).map(|v| v.floor() as i32));
    let (min, max) = ([a[0].min(b[0]), a[1].min(b[1])], [a[0].max(b[0]), a[1].max(b[1])]);
    if min.iter().any(|&v| v < -30_000_000) || max.iter().any(|&v| v >= 30_000_000) {
        return Err(CommandError::failed("argument.pos.outofworld"));
    }
    let (min, max) = (min.map(|v| v >> 4), max.map(|v| v >> 4));
    let count = (max[0] - min[0] + 1) as i64 * (max[1] - min[1] + 1) as i64;
    if count > MOST_CHUNKS {
        return Err(CommandError::failed(format!("commands.forceload.toobig: {MOST_CHUNKS} {count}")));
    }
    let mut tracker = Tracker::default();
    for x in min[0]..=max[0] {
        for z in min[1]..=max[1] {
            tracker.track(sim.set_chunk_forced((x, z), add));
        }
    }
    tracker.result(if add { "commands.forceload.added.failure" } else { "commands.forceload.removed.failure" })
}

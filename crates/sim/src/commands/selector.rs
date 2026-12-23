//! Entity selectors: `EntitySelectorParser`, its options, and `EntitySelector`.

use super::args::read_identifier;
use super::range::Range;
use super::reader::{CommandError, Parsed, Reader};
use super::snbt::{matches, read_compound};
use super::source::Source;
use crate::Sim;
use crate::mob::kinds::villager::Profession;
use crate::minecart::wrap_degrees;
use rdk_core::nbt::Nbt;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Order {
    Arbitrary,
    Nearest,
    Furthest,
    Random,
}

/// A predicate an option adds; the flag is whether it was written with `!`.
#[derive(Clone, Debug)]
enum Test {
    Alive,
    Name(String, bool),
    XRot(f32, f32),
    YRot(f32, f32),
    Level(Range<i32>),
    GameMode(String, bool),
    Team(String, bool),
    TypeTag(String, bool),
    Type(String, bool),
    Tag(String, bool),
    Nbt(Nbt, bool),
    Scores(Vec<(String, Range<i32>)>),
    /// An option the simulator has no data for.
    Unsupported(&'static str),
}

#[derive(Clone, Debug)]
pub(crate) struct Selector {
    max: usize,
    entities: bool,
    order: Order,
    current: bool,
    name: Option<String>,
    uuid: Option<u128>,
    tests: Vec<Test>,
    distance: Option<Range<f64>>,
    at: [Option<f64>; 3],
    delta: [Option<f64>; 3],
    /// The ids of loot conditions, and whether each is not to hold.
    predicates: Vec<(String, bool)>,
}

/// `InvertableSetOptionState.Limitation`.
#[derive(Clone, Copy, PartialEq)]
enum Limited {
    None,
    Single,
    Multiple,
}

/// What the options read so far forbid.
struct Once {
    name: Limited,
    gamemode: Limited,
    team: Limited,
    kind: Limited,
    seen: Vec<&'static str>,
    type_tags: Vec<String>,
}

/// `UUID.fromString`: five hexadecimal groups, each cut to its width.
pub(crate) fn parse_uuid(s: &str) -> Option<u128> {
    let parts: Vec<&str> = s.split('-').collect();
    if parts.len() != 5 || s.len() > 36 {
        return None;
    }
    let mut out = 0u128;
    for (part, bits) in parts.iter().zip([32, 16, 16, 16, 48]) {
        if part.is_empty() || !part.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let n = u128::from_str_radix(part, 16).ok()? & ((1 << bits) - 1);
        out = out << bits | n;
    }
    Some(out)
}

impl Sim {
    /// `Entity.getUUID`: the one it was loaded with, or the one the simulator saves for it.
    pub(crate) fn entity_uuid(&self, i: usize) -> u128 {
        let e = &self.entities[i];
        match e.rest.get("UUID") {
            Some(Nbt::IntArray(a)) if a.len() == 4 => a.iter().fold(0, |n, &v| n << 32 | v as u32 as u128),
            _ => e.uid as u128,
        }
    }

    pub(crate) fn entity_with_uuid(&self, uuid: u128) -> Option<usize> {
        (0..self.entities.len()).find(|&i| self.entities[i].alive && self.entity_uuid(i) == uuid)
    }

    /// `PlayerList.getPlayerByName`.
    pub(crate) fn player_named(&self, name: &str) -> Option<usize> {
        let named = |i: usize| self.entity_plain_name(i).is_some_and(|n| crate::command::java_eq_ignore_case(&n, name));
        (0..self.entities.len()).find(|&i| self.entities[i].alive && self.is_player(i) && named(i))
    }

    /// `Entity.getScoreboardName`: a player's name, or the UUID.
    pub(crate) fn scoreboard_name(&self, i: usize) -> String {
        if self.is_player(i) {
            return self.entity_plain_name(i).unwrap_or_default();
        }
        let h = format!("{:032x}", self.entity_uuid(i));
        format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
    }

    /// `getPlainTextName`, and whether that is sure. An entity without a custom name goes by its
    /// type. The game data has the names of items only: a mob's is on its spawn egg, and a boat or
    /// a minecart is called what its item is. Any other is guessed from the id.
    fn plain_name(&self, i: usize) -> (String, bool) {
        if let Some(name) = self.entity_plain_name(i) {
            return (name, true);
        }
        let mut id = self.entity_type_id(i);
        let item_name = |id: &str| self.p.data.item(id).and_then(|it| it.name.clone());
        let known = match &self.entities[i].kind {
            crate::EntityKind::Item { stack, .. } => {
                id = stack.item.clone();
                self.own_name(stack)
            }
            crate::EntityKind::Boat(_) | crate::EntityKind::Minecart(_) => item_name(&id),
            // `Villager.getTypeName` is its profession's.
            _ if id == "minecraft:villager" => {
                let work = self.villager_profession(i);
                if work != Profession::None {
                    id = work.name().to_string();
                }
                None
            }
            _ => item_name(&format!("{id}_spawn_egg")).and_then(|n| n.strip_suffix(" Spawn Egg").map(str::to_string)),
        };
        if let Some(name) = known {
            return (name, true);
        }
        let words = id.split(':').next_back().unwrap_or("").split('_').map(|w| {
            let (first, rest) = w.split_at(w.len().min(1));
            format!("{}{rest}", first.to_uppercase())
        });
        (words.collect::<Vec<_>>().join(" "), false)
    }
}

impl Selector {
    fn new() -> Selector {
        Selector {
            max: 1,
            entities: true,
            order: Order::Arbitrary,
            current: false,
            name: None,
            uuid: None,
            tests: Vec::new(),
            distance: None,
            at: [None; 3],
            delta: [None; 3],
            predicates: Vec::new(),
        }
    }

    /// `EntityArgument.parse`: one entity or many, any or players only.
    pub(crate) fn parse_argument(sim: &Sim, r: &mut Reader, single: bool, players: bool) -> Parsed<Selector> {
        let s = Selector::parse(sim, r)?;
        if s.max > 1 && single {
            let key = if players { "argument.player.toomany" } else { "argument.entity.toomany" };
            return Err(r.error_at(0, key));
        }
        if s.entities && players && !s.current {
            return Err(r.error_at(0, "argument.player.entities"));
        }
        Ok(s)
    }

    /// `EntitySelectorParser.parse`.
    pub(crate) fn parse(sim: &Sim, r: &mut Reader) -> Parsed<Selector> {
        let mut s = Selector::new();
        if r.peek() != Some('@') {
            // `parseNameOrUUID`.
            let start = r.cursor;
            let name = r.read_string()?;
            s.uuid = parse_uuid(&name);
            if s.uuid.is_none() {
                if name.is_empty() || name.encode_utf16().count() > 16 {
                    return Err(r.error_at(start, "argument.entity.invalid"));
                }
                s.entities = false;
                s.name = Some(name);
            }
            return Ok(s);
        }
        r.skip();
        let start = r.cursor;
        let Some(kind) = r.peek() else { return Err(r.error("argument.entity.selector.missing")) };
        r.skip();
        match kind {
            'a' => (s.max, s.entities) = (usize::MAX, false),
            'e' => (s.max, s.entities) = (usize::MAX, true),
            'n' => s.order = Order::Nearest,
            'p' => (s.order, s.entities) = (Order::Nearest, false),
            'r' => (s.order, s.entities) = (Order::Random, false),
            's' => s.current = true,
            _ => return Err(r.error_at(start, format!("argument.entity.selector.unknown: @{kind}"))),
        }
        if matches!(kind, 'e' | 'n') {
            s.tests.push(Test::Alive);
        }
        if r.peek() == Some('[') {
            r.skip();
            s.options(sim, r)?;
        }
        Ok(s)
    }

    /// `parseOptions`; the tests hold in any order.
    fn options(&mut self, sim: &Sim, r: &mut Reader) -> Parsed<()> {
        let mut once = Once {
            name: Limited::None,
            gamemode: Limited::None,
            team: Limited::None,
            kind: Limited::None,
            seen: Vec::new(),
            type_tags: Vec::new(),
        };
        r.skip_whitespace();
        while r.peek().is_some_and(|c| c != ']') {
            r.skip_whitespace();
            let start = r.cursor;
            let key = r.read_string()?;
            let Some(&key) = OPTIONS.iter().find(|k| **k == key) else {
                return Err(r.error_at(start, format!("argument.entity.options.unknown: {key}")));
            };
            let limited = match key {
                "name" => once.name == Limited::Single,
                "gamemode" => once.gamemode == Limited::Single,
                "team" => once.team == Limited::Single,
                "type" => once.kind == Limited::Single,
                "tag" | "nbt" | "predicate" => false,
                "limit" | "sort" => self.current || once.seen.contains(&key),
                _ => once.seen.contains(&key),
            };
            if limited {
                return Err(r.error_at(start, format!("argument.entity.options.inapplicable: {key}")));
            }
            r.skip_whitespace();
            if r.peek() != Some('=') {
                return Err(r.error_at(start, format!("argument.entity.options.valueless: {key}")));
            }
            r.skip();
            r.skip_whitespace();
            self.option(sim, r, key, &mut once)?;
            once.seen.push(key);
            r.skip_whitespace();
            match r.peek() {
                Some(',') => r.skip(),
                Some(']') | None => break,
                _ => return Err(r.error("argument.entity.options.unterminated")),
            }
        }
        if r.peek().is_none() {
            return Err(r.error("argument.entity.options.unterminated"));
        }
        r.skip();
        Ok(())
    }

    /// One option of `EntitySelectorOptions`.
    fn option(&mut self, sim: &Sim, r: &mut Reader, key: &'static str, once: &mut Once) -> Parsed<()> {
        let start = r.cursor;
        let axis = |c: char| "xyz".find(c).unwrap_or(0);
        match key {
            "x" | "y" | "z" => self.at[axis(key.chars().last().unwrap_or('x'))] = Some(r.read_double()?),
            "dx" | "dy" | "dz" => self.delta[axis(key.chars().last().unwrap_or('x'))] = Some(r.read_double()?),
            "distance" => {
                let range = Range::<f64>::read_ordered(r)?;
                if range.min.is_some_and(|n| n < 0.0) || range.max.is_some_and(|n| n < 0.0) {
                    return Err(r.error_at(start, "argument.entity.options.distance.negative"));
                }
                self.distance = Some(range);
            }
            "level" => {
                let range = Range::<i32>::read_ordered(r)?;
                if range.min.is_some_and(|n| n < 0) || range.max.is_some_and(|n| n < 0) {
                    return Err(r.error_at(start, "argument.entity.options.level.negative"));
                }
                self.entities = false;
                self.tests.push(Test::Level(range));
            }
            "x_rotation" | "y_rotation" => {
                let range = Range::<f32>::read(r)?;
                let (min, max) = (wrap_degrees(range.min.unwrap_or(0.0)), wrap_degrees(range.max.unwrap_or(359.0)));
                self.tests.push(if key == "x_rotation" { Test::XRot(min, max) } else { Test::YRot(min, max) });
            }
            "limit" => {
                let n = r.read_int()?;
                if n < 1 {
                    return Err(r.error_at(start, "argument.entity.options.limit.toosmall"));
                }
                self.max = n as usize;
            }
            "sort" => {
                self.order = match r.read_unquoted().as_str() {
                    "nearest" => Order::Nearest,
                    "furthest" => Order::Furthest,
                    "random" => Order::Random,
                    "arbitrary" => Order::Arbitrary,
                    other => {
                        return Err(r.error_at(start, format!("argument.entity.options.sort.irreversible: {other}")));
                    }
                }
            }
            "tag" => {
                let inverted = invert(r);
                self.tests.push(Test::Tag(r.read_unquoted(), inverted));
            }
            "nbt" => {
                let inverted = invert(r);
                self.tests.push(Test::Nbt(read_compound(r)?, inverted));
            }
            "scores" => {
                let mut scores = Vec::new();
                r.expect('{')?;
                r.skip_whitespace();
                while r.peek().is_some_and(|c| c != '}') {
                    r.skip_whitespace();
                    let name = r.read_unquoted();
                    r.skip_whitespace();
                    r.expect('=')?;
                    r.skip_whitespace();
                    let range = Range::<i32>::read_ordered(r)?;
                    scores.retain(|(n, _)| *n != name);
                    scores.push((name, range));
                    r.skip_whitespace();
                    if r.peek() == Some(',') {
                        r.skip();
                    }
                }
                r.expect('}')?;
                if !scores.is_empty() {
                    self.tests.push(Test::Scores(scores));
                }
            }
            "predicate" => {
                let inverted = invert(r);
                self.predicates.push((read_identifier(r)?, inverted));
            }
            "advancements" => {
                // The braces are balanced and hold nothing quoted.
                r.expect('{')?;
                let mut depth = 1;
                while depth > 0 {
                    match r.peek() {
                        Some('{') => depth += 1,
                        Some('}') => depth -= 1,
                        Some(_) => {}
                        None => return Err(r.error("parsing.expected: }")),
                    }
                    r.skip();
                }
                self.entities = false;
                self.tests.push(Test::Unsupported("advancements"));
            }
            _ => self.invertable(sim, r, key, once)?,
        }
        Ok(())
    }

    /// `name`, `gamemode`, `team` and `type`: one plain value, or any number behind `!`.
    fn invertable(&mut self, sim: &Sim, r: &mut Reader, key: &'static str, once: &mut Once) -> Parsed<()> {
        let start = r.cursor;
        let inverted = invert(r);
        let state = match key {
            "name" => &mut once.name,
            "gamemode" => &mut once.gamemode,
            "team" => &mut once.team,
            _ => &mut once.kind,
        };
        let allowed = if inverted { *state != Limited::Single } else { *state == Limited::None };
        let refused = format!("argument.entity.options.inapplicable: {key}");
        if key == "type" && r.peek() == Some('#') {
            r.skip();
            r.skip_whitespace();
            let tag = read_identifier(r)?;
            if once.type_tags.contains(&tag) {
                return Err(r.error_at(start, refused));
            }
            *state = Limited::Multiple;
            once.type_tags.push(tag.clone());
            self.tests.push(Test::TypeTag(tag, inverted));
            return Ok(());
        }
        // A name and a team are read before the refusal; the cursor goes back either way.
        if !allowed {
            return Err(r.error_at(start, refused));
        }
        self.tests.push(match key {
            "name" => Test::Name(r.read_string()?, inverted),
            "team" => Test::Team(r.read_unquoted(), inverted),
            "gamemode" => {
                let mode = r.read_unquoted();
                if !["survival", "creative", "adventure", "spectator"].contains(&mode.as_str()) {
                    return Err(r.error_at(start, format!("argument.entity.options.mode.invalid: {mode}")));
                }
                self.entities = false;
                Test::GameMode(mode, inverted)
            }
            _ => {
                let id = read_identifier(r)?;
                if !sim.p.data.entities.iter().any(|(known, _)| *known == id) {
                    return Err(r.error_at(start, format!("argument.entity.options.type.invalid: {id}")));
                }
                if id == "minecraft:player" && !inverted {
                    self.entities = false;
                }
                Test::Type(id, inverted)
            }
        });
        *state = if inverted { Limited::Multiple } else { Limited::Single };
        Ok(())
    }

    /// `findEntities`, and `findPlayers` for a selector of players.
    pub(crate) fn find(&self, sim: &mut Sim, source: &Source) -> Parsed<Vec<u64>> {
        if let Some(Test::Unsupported(what)) = self.tests.iter().find(|t| matches!(t, Test::Unsupported(_))) {
            return Err(CommandError::unsupported(format!("the simulator has no `{what}` for a selector")));
        }
        if let Some(name) = &self.name {
            return Ok(sim.with_found(|s| s.player_named(name), |s, i| s.entities[i].uid).into_iter().collect());
        }
        if let Some(uuid) = self.uuid {
            return Ok(sim.with_found(|s| s.entity_with_uuid(uuid), |s, i| s.entities[i].uid).into_iter().collect());
        }
        let pos: [f64; 3] = std::array::from_fn(|k| self.at[k].unwrap_or(source.pos[k]));
        // `isWorldLimited`: a place or a distance keeps to the level of the source.
        let limited = self.distance.is_some() || self.at.iter().chain(&self.delta).any(Option::is_some);
        let levels = match source.entity.filter(|_| self.current) {
            Some(uid) => sim.with_entity(uid, |s, _| s.dimension()).into_iter().collect(),
            None if limited || self.current => vec![source.dimension],
            None => sim.all_levels(),
        };
        let mut found = Vec::new();
        for d in levels {
            found.extend(sim.in_level(d, |s| self.find_in_level(s, pos, source)).unwrap_or_default());
        }
        if !self.entities && !limited {
            // `PlayerList.getPlayers`: in the order they joined.
            found.sort_by_key(|f| f.0);
        }
        let distance = |p: [f64; 3]| crate::entity::len_sqr([p[0] - pos[0], p[1] - pos[1], p[2] - pos[2]]);
        if found.len() > 1 {
            match self.order {
                Order::Arbitrary => {}
                Order::Nearest => found.sort_by(|a, b| distance(a.1).total_cmp(&distance(b.1))),
                Order::Furthest => found.sort_by(|a, b| distance(b.1).total_cmp(&distance(a.1))),
                Order::Random => {
                    // `Collections.shuffle` with a generator of its own, seeded by the clock.
                    let mut random = crate::random::LegacyRandom::new(sim.entity_seeds.next_long());
                    for k in (2..=found.len()).rev() {
                        found.swap(k - 1, random.next_int(k as i32) as usize);
                    }
                    sim.chance(source.noted_at, "which entities a random selector picks is drawn by chance");
                }
            }
        }
        found.truncate(self.max);
        Ok(found.into_iter().map(|(uid, _)| uid).collect())
    }

    /// `addEntities`: the ids of what the selector fits in one level, each with its place.
    fn find_in_level(&self, sim: &mut Sim, pos: [f64; 3], source: &Source) -> Vec<(u64, [f64; 3])> {
        let area = self.area().map(|a| -> [f64; 6] { std::array::from_fn(|k| a[k] + pos[k % 3]) });
        let mut found: Vec<usize> = match (self.current, area) {
            // The sender itself, even one that an earlier command removed.
            (true, _) => source.entity.and_then(|uid| sim.find_entity(uid)).into_iter().collect(),
            // `Level.getEntities` in a box goes by section, without one by when they came.
            (false, Some(a)) if self.entities => sim.entities_in(&a, |_| true),
            _ => (0..sim.entities.len()).filter(|&i| sim.entities[i].alive).collect(),
        };
        self.note_guessed_names(sim, &found, pos, area, source);
        let near = found.clone();
        found.retain(|&i| self.matches(sim, i, pos, area, true));
        for (id, inverted) in &self.predicates {
            // One that is not there never holds, inverted or not.
            if !sim.p.data.predicates.contains_key(id) {
                found.clear();
            }
            let test = serde_json::Value::String(id.clone());
            found.retain(|&i| sim.predicate_holds(&test, Some(i), sim.entities[i].pos, source.noted_at) != *inverted);
        }
        let mut found: Vec<(usize, [f64; 3])> = found.into_iter().map(|i| (i, sim.entities[i].pos)).collect();
        if let (false, true, Some(area)) = (self.current, self.entities, area) {
            self.add_dragon_parts(sim, &near, &mut found, pos, &area, source);
        }
        found.into_iter().map(|(i, at)| (sim.entities[i].uid, at)).collect()
    }

    /// The parts `Level.getEntities` in a box offers right after each ender dragon, which stand
    /// for the dragon here. A part has no tag, score, team or data of its own.
    fn add_dragon_parts(
        &self,
        sim: &mut Sim,
        near: &[usize],
        found: &mut Vec<(usize, [f64; 3])>,
        pos: [f64; 3],
        area: &[f64; 6],
        source: &Source,
    ) {
        for &i in near {
            if sim.entity_type_id(i) != "minecraft:ender_dragon" {
                continue;
            }
            if !self.predicates.is_empty() {
                let parts = sim.dragon_parts(sim.entities[i].uid);
                if parts.iter().any(|p| crate::entity::intersects(area, &p.aabb()) && self.in_distance(p.pos, pos)) {
                    sim.note(source.noted_at, "a selector asks a predicate of the parts of an ender dragon, which are left out");
                }
                continue;
            }
            let holds = |t: &Test| match t {
                Test::Alive => true,
                Test::Name(name, not) => (name == "Ender Dragon") != *not,
                Test::XRot(min, max) | Test::YRot(min, max) => turned(0.0, *min, *max),
                Test::Team(name, not) => name.is_empty() != *not,
                Test::Tag(tag, not) => tag.is_empty() != *not,
                Test::TypeTag(..) | Test::Type(..) => t.holds(sim, i),
                Test::Nbt(want, not) => matches!(want, Nbt::Compound(m) if m.is_empty()) != *not,
                Test::Scores(scores) => scores.is_empty(),
                Test::Level(_) | Test::GameMode(..) | Test::Unsupported(_) => false,
            };
            if !self.tests.iter().all(holds) {
                continue;
            }
            let mut parts = sim.dragon_parts(sim.entities[i].uid);
            parts.retain(|p| crate::entity::intersects(area, &p.aabb()) && self.in_distance(p.pos, pos));
            if parts.is_empty() {
                continue;
            }
            let after = found.iter().position(|f| near.iter().position(|&n| n == f.0) > near.iter().position(|&n| n == i));
            let at = after.unwrap_or(found.len());
            found.splice(at..at, parts.into_iter().map(|p| (i, p.pos)));
            sim.note(source.noted_at, "a selector finds parts of an ender dragon, for which the dragon itself is taken");
        }
    }

    /// Whether `distance` holds for something at `at`.
    fn in_distance(&self, at: [f64; 3], pos: [f64; 3]) -> bool {
        let d = crate::entity::len_sqr([at[0] - pos[0], at[1] - pos[1], at[2] - pos[2]]);
        self.distance.as_ref().is_none_or(|r| {
            r.min.is_none_or(|m| m * m <= d) && r.max.is_none_or(|m| m * m >= d)
        })
    }

    /// `createAabb`, or the box around `distance`.
    fn area(&self) -> Option<[f64; 6]> {
        if self.delta.iter().all(Option::is_none) {
            let m = self.distance.as_ref()?.max?;
            return Some([-m, -m, -m, m + 1.0, m + 1.0, m + 1.0]);
        }
        let d = self.delta.map(|d| d.unwrap_or(0.0));
        let low = d.map(|v| if v < 0.0 { v } else { 0.0 });
        let high = d.map(|v| if v < 0.0 { 1.0 } else { v + 1.0 });
        Some([low[0], low[1], low[2], high[0], high[1], high[2]])
    }

    /// Notes the entities that only a name the simulator is not sure of picks or leaves out.
    fn note_guessed_names(
        &self,
        sim: &mut Sim,
        found: &[usize],
        pos: [f64; 3],
        area: Option<[f64; 6]>,
        source: &Source,
    ) {
        if !self.tests.iter().any(|t| matches!(t, Test::Name(..))) {
            return;
        }
        for &i in found {
            let (name, sure) = sim.plain_name(i);
            if !sure && self.matches(sim, i, pos, area, false) {
                let id = sim.entity_type_id(i);
                let what = format!("the game data lacks the name of {id}, which `name=` takes to be `{name}`");
                sim.note(source.noted_at, what);
            }
        }
    }

    /// Whether everything holds for an entity; without `names`, whatever it is called.
    fn matches(&self, sim: &Sim, i: usize, pos: [f64; 3], area: Option<[f64; 6]>, names: bool) -> bool {
        let e = &sim.entities[i];
        let holds = |t: &Test| !names && matches!(t, Test::Name(..)) || t.holds(sim, i);
        if !self.entities && !sim.is_player(i) || !self.tests.iter().all(holds) {
            return false;
        }
        if area.is_some_and(|a| !crate::entity::intersects(&a, &e.aabb())) {
            return false;
        }
        self.in_distance(e.pos, pos)
    }
}

const OPTIONS: &[&str] = &[
    "name", "distance", "level", "x", "y", "z", "dx", "dy", "dz", "x_rotation", "y_rotation", "limit", "sort",
    "gamemode", "team", "type", "tag", "nbt", "scores", "advancements", "predicate",
];

/// `shouldInvertValue`.
fn invert(r: &mut Reader) -> bool {
    r.skip_whitespace();
    let inverted = r.peek() == Some('!');
    if inverted {
        r.skip();
        r.skip_whitespace();
    }
    inverted
}

/// Whether a rotation is in a range, which may go over the half turn.
fn turned(rot: f32, min: f32, max: f32) -> bool {
    let rot = wrap_degrees(rot);
    if min > max { rot >= min || rot <= max } else { rot >= min && rot <= max }
}

impl Test {
    fn holds(&self, sim: &Sim, i: usize) -> bool {
        let e = &sim.entities[i];
        match self {
            // `LivingEntity.isAlive` also asks for health.
            Test::Alive => e.alive && (!sim.is_living(i) || sim.living(i).health > 0.0),
            Test::Name(name, not) => (sim.plain_name(i).0 == *name) != *not,
            Test::XRot(min, max) => turned(sim.entity_rot(i).1, *min, *max),
            Test::YRot(min, max) => turned(sim.entity_y_rot(i), *min, *max),
            Test::Level(range) => sim.player_experience(e.uid).is_some_and(|x| range.holds(x.level)),
            Test::GameMode(mode, not) => sim.player_state(i).is_some_and(|p| {
                (p.game_mode() == mode) != *not
            }),
            Test::Team(name, not) => {
                let team = sim.team_of(i).map_or("", |t| t.name.as_str());
                (team == name) != *not
            }
            Test::TypeTag(tag, not) => sim.entity_type_is(i, tag) != *not,
            Test::Type(id, not) => (sim.entity_type_id(i) == *id) != *not,
            Test::Tag(tag, not) if tag.is_empty() => e.tags.is_empty() != *not,
            Test::Tag(tag, not) => e.tags.contains(tag) != *not,
            Test::Nbt(want, not) => {
                matches(want, &sim.entity_tag_to_compare(i)) != *not
            }
            Test::Scores(scores) => {
                let who = sim.scoreboard_name(i);
                scores.iter().all(|(o, range)| sim.scoreboard.score(&who, o).is_some_and(|v| range.holds(v)))
            }
            Test::Unsupported(_) => false,
        }
    }
}

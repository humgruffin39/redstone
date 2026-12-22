//! Comparing two builds: a schematic with another, or with what stands in a world.
//!
//! The two are first laid over each other, turned and moved as fits best. What only passes, such as
//! power, and what a block works out from its neighbours are left out unless asked for.

use rdk_core::nbt::{Nbt, to_snbt};
use rdk_core::role::{self, Role};
use rdk_core::transform::{Mirror, Rotation, mirror_state, rotate_state};
use rdk_core::{Area, BlockState, Dir, Entity, Pos, Volume, full_name};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;

/// How to compare.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Find how the actual build is moved and turned; without it both are taken as they lie.
    pub align: bool,
    /// Also try the actual build mirrored, when no turn alone makes it fit well.
    pub mirror: bool,
    /// Also report power, lamps, fence sides and the like.
    pub passing: bool,
    /// Compare what containers, signs and other block entities hold.
    pub contents: bool,
    /// Compare minecarts, item frames and other entities.
    pub entities: bool,
    /// Report what the actual build has outside the expected one's box, as for two schematics. A
    /// world always has more around a build.
    pub outside: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options { align: true, mirror: false, passing: false, contents: true, entities: true, outside: true }
    }
}

impl Options {
    /// For a build in a world, which has other things around it.
    pub fn in_world() -> Options {
        Options { outside: false, ..Options::default() }
    }
}

/// What is wrong at one place.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fault {
    Missing,
    Extra,
    /// Another block.
    Wrong,
    /// The right block, put another way round.
    Turned,
    /// The right block, set differently: a delay, a mode, water in it.
    Set,
    /// A container, sign or other block entity holding something else.
    Contents,
    /// Only power or a shape that follows the neighbours differs.
    Passing,
}

impl Fault {
    pub fn name(self) -> &'static str {
        match self {
            Fault::Missing => "missing",
            Fault::Extra => "extra",
            Fault::Wrong => "wrong block",
            Fault::Turned => "turned",
            Fault::Set => "set differently",
            Fault::Contents => "contents",
            Fault::Passing => "passing state",
        }
    }
}

/// One difference.
#[derive(Clone, Debug, Serialize)]
pub struct Difference {
    pub fault: Fault,
    /// Where, in the expected build.
    pub at: Pos,
    /// The same place in the actual build, as it lies there.
    pub actual_at: Pos,
    /// The block concerned, or what was expected and what is there.
    pub what: String,
}

/// How the actual build lies: it is mirrored, turned, then moved to fit over the expected one.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub struct Alignment {
    pub mirror: Mirror,
    pub rotation: Rotation,
    /// What is added to a position in the mirrored and turned build.
    pub shift: Pos,
    /// The box of the actual build, whose lowest corner stays put when it is turned.
    #[serde(skip)]
    from: Area,
}

impl Alignment {
    /// Whether the two lie alike.
    pub fn is_identity(&self) -> bool {
        self.mirror == Mirror::None && self.rotation == Rotation::None && self.shift == Pos::ZERO
    }

    /// Where in the actual build the place `p` of the expected one is.
    pub fn to_actual(&self, p: Pos) -> Pos {
        let back = match self.rotation {
            Rotation::Cw90 => Rotation::Ccw90,
            Rotation::Ccw90 => Rotation::Cw90,
            r => r,
        };
        let far = self.rotation.pos(self.mirror.pos(self.from.max - self.from.min));
        let corner = Pos::new(far.x.min(0), 0, far.z.min(0));
        self.mirror.pos(back.pos(p - self.shift - self.from.min + corner)) + self.from.min
    }
}

/// Differences lying close together.
#[derive(Clone, Debug, Serialize)]
pub struct Group {
    pub area: Area,
    pub differences: Vec<Difference>,
}

/// What comparing gave.
#[derive(Clone, Debug, Serialize)]
pub struct Comparison {
    pub alignment: Alignment,
    /// Blocks that are the same in both, whatever passes.
    pub same: usize,
    /// Of those, how many differ in what passes.
    pub passing: usize,
    /// The biggest group first.
    pub groups: Vec<Group>,
    /// An item or two left over from building in a container the design has empty, where nothing
    /// reads it: not a difference of the machine.
    pub leftovers: Vec<Difference>,
}

impl Comparison {
    pub fn is_same(&self) -> bool {
        self.groups.is_empty()
    }

    pub fn differences(&self) -> impl Iterator<Item = &Difference> {
        self.groups.iter().flat_map(|g| &g.differences)
    }

    /// Forgets the differences for which `out` holds.
    pub fn leave_out(&mut self, out: impl Fn(&Difference) -> bool) {
        let kept = std::mem::take(&mut self.groups).into_iter().flat_map(|g| g.differences);
        self.groups = group(kept.filter(|d| !out(d)).collect());
    }

    pub fn count(&self, fault: Fault) -> usize {
        self.differences().filter(|d| d.fault == fault).count()
    }

    /// The result in words, at most `groups` groups of it.
    pub fn text(&self, groups: usize) -> String {
        let mut out = String::new();
        let a = &self.alignment;
        if !a.is_identity() {
            out.push_str("laid over:");
            if a.mirror != Mirror::None {
                write!(out, " mirrored {:?},", a.mirror).unwrap();
            }
            if a.rotation != Rotation::None {
                write!(out, " turned {:?},", a.rotation).unwrap();
            }
            writeln!(out, " moved by {}", a.shift).unwrap();
        }
        write!(out, "{} blocks the same", self.same).unwrap();
        if self.passing > 0 {
            write!(out, " ({} differ only in power or shape)", self.passing).unwrap();
        }
        let total = self.differences().count();
        let left = |out: &mut String| {
            for d in &self.leftovers {
                writeln!(out, "left over from building, harmless, take it out: {} at {}", d.what, d.at).unwrap();
            }
        };
        if total == 0 {
            out.push_str(", no differences\n");
            left(&mut out);
            return out;
        }
        writeln!(out, ", {total} differences in {} places", self.groups.len()).unwrap();
        for (i, g) in self.groups.iter().take(groups).enumerate() {
            if g.area.min == g.area.max {
                writeln!(out, "{}. at {}", i + 1, g.area.min).unwrap();
            } else {
                writeln!(out, "{}. {} to {}", i + 1, g.area.min, g.area.max).unwrap();
            }
            let mut lines: BTreeMap<(Fault, &str), Vec<Pos>> = BTreeMap::new();
            for d in &g.differences {
                lines.entry((d.fault, &d.what)).or_default().push(d.at);
            }
            for ((fault, what), at) in lines {
                writeln!(out, "   {}: {}{what} at {}", fault.name(), times(at.len()), places(&at)).unwrap();
            }
        }
        if self.groups.len() > groups {
            writeln!(out, "and {} more places", self.groups.len() - groups).unwrap();
        }
        left(&mut out);
        out
    }
}

fn times(n: usize) -> String {
    if n == 1 { String::new() } else { format!("{n} x ") }
}

/// The first few positions, or the box they fill.
fn places(at: &[Pos]) -> String {
    const SHOWN: usize = 4;
    let list = |ps: &[Pos]| ps.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ");
    if at.len() <= SHOWN {
        return list(at);
    }
    let area = at.iter().map(|&p| Area::point(p)).reduce(|a, b| a.union(&b)).expect("not empty");
    if area.volume() == at.len() {
        return format!("all of {} to {}", area.min, area.max);
    }
    format!("{} and {} more", list(&at[..SHOWN]), at.len() - SHOWN)
}

/// What comparing two states gives; `None` when they are the same.
pub fn compare_states(expected: &BlockState, actual: &BlockState) -> Option<(Fault, String)> {
    if expected == actual {
        return None;
    }
    let (e, a) = (settled(expected), settled(actual));
    match (role::is_unbuilt(&e), role::is_unbuilt(&a)) {
        (true, true) if e.is_air() && a.is_air() => return None,
        (true, true) => return Some((Fault::Passing, format!("{e}, now {a}"))),
        (false, true) => return Some((Fault::Missing, role::built(&e).to_string())),
        (true, false) => return Some((Fault::Extra, role::built(&a).to_string())),
        _ => {}
    }
    if e.name != a.name {
        return Some((Fault::Wrong, format!("{}, not {}", role::built(&a), role::built(&e))));
    }
    let mut worst = Fault::Passing;
    let mut said: [Vec<String>; 3] = Default::default();
    let keys: std::collections::BTreeSet<&str> = e.props.iter().chain(&a.props).map(|(k, _)| k.as_str()).collect();
    for key in keys {
        // A file may leave out what stands at its default.
        let (Some(x), Some(y)) = (e.get(key), a.get(key)) else { continue };
        if x == y {
            continue;
        }
        // A door that power opened on one side alone is not a door left open.
        let roles = [role::role(&e, key), role::role(&a, key)];
        let (fault, i) = if roles.iter().any(|r| matches!(r, Role::Passing | Role::Shaped)) {
            (Fault::Passing, 2)
        } else if roles[0] == Role::Turned {
            (Fault::Turned, 0)
        } else {
            (Fault::Set, 1)
        };
        worst = worst.min(fault);
        said[i].push(format!("{key} {y}, not {x}"));
    }
    if let (Some(x), Some(y)) = (role::wire_cross(&e), role::wire_cross(&a))
        && x != y
    {
        let name = |cross| if cross { "a cross" } else { "a dot" };
        return Some((Fault::Set, format!("{}: {}, not {}", e.short_name(), name(y), name(x))));
    }
    let [turned, set, passing] = said;
    let said = if worst == Fault::Passing { passing } else { [turned, set].concat() };
    (!said.is_empty()).then(|| (worst, format!("{}: {}", e.short_name(), said.join("; "))))
}

/// A bubble column is the water source it rises through.
fn settled(s: &BlockState) -> BlockState {
    if s.is("bubble_column") { BlockState::new("water").with("level", "0") } else { s.clone() }
}

/// Verdicts by palette entry, since a build repeats few states many times.
struct Verdicts<'a> {
    expected: &'a Volume,
    actual: &'a Volume,
    known: HashMap<(u32, u32), Option<(Fault, String)>>,
    air: BlockState,
}

/// Stands for a place outside the actual build.
const OUTSIDE: u32 = u32::MAX;

impl<'a> Verdicts<'a> {
    fn new(expected: &'a Volume, actual: &'a Volume) -> Verdicts<'a> {
        Verdicts { expected, actual, known: HashMap::new(), air: BlockState::air() }
    }

    fn at(&mut self, e: u32, p: Pos) -> &Option<(Fault, String)> {
        let actual = self.actual;
        let a = if actual.area.contains(p) { actual.blocks[actual.area.index(p)] } else { OUTSIDE };
        let (expected, air) = (self.expected, &self.air);
        self.known.entry((e, a)).or_insert_with(|| {
            compare_states(&expected.palette[e as usize], actual.palette.get(a as usize).unwrap_or(air))
        })
    }
}

/// The places of a volume with something built, each with its palette index.
fn built(v: &Volume) -> Vec<(Pos, u32)> {
    let solid: Vec<bool> = v.palette.iter().map(|s| !role::is_unbuilt(s)).collect();
    v.area.iter().zip(&v.blocks).filter(|(_, i)| solid[**i as usize]).map(|(p, &i)| (p, i)).collect()
}

/// Compares `actual` with `expected`.
pub fn compare(expected: &Volume, actual: &Volume, opts: &Options) -> Comparison {
    let solid = built(expected);
    let (laid, alignment) = if opts.align {
        align(expected, &solid, actual, opts)
    } else {
        let a = Alignment { mirror: Mirror::None, rotation: Rotation::None, shift: Pos::ZERO, from: actual.area };
        (actual.clone(), a)
    };
    let actual = laid.moved_to(laid.area.min + alignment.shift);
    let mut verdicts = Verdicts::new(expected, &actual);
    let mut found = Vec::new();
    let mut push = |fault, at, what| found.push(Difference { fault, at, actual_at: alignment.to_actual(at), what });
    let mut leftovers = Vec::new();
    let (mut same, mut passing) = (0, 0);
    for (i, p) in expected.area.iter().enumerate() {
        let e = expected.blocks[i];
        let there = !role::is_unbuilt(&expected.palette[e as usize]);
        match verdicts.at(e, p) {
            None => same += usize::from(there),
            Some((Fault::Passing, what)) => {
                same += usize::from(there);
                passing += usize::from(there);
                if opts.passing {
                    push(Fault::Passing, p, what.clone());
                }
            }
            Some((fault, what)) => {
                push(*fault, p, what.clone());
                continue;
            }
        }
        if opts.contents && there {
            let (x, y) = (expected.block_entities.get(&p), actual.block_entities.get(&p));
            let left = is_left_over(expected, p, x, y);
            for what in contents(x, y) {
                let name = expected.palette[e as usize].short_name();
                let what = format!("{name}: {what}");
                if left {
                    let actual_at = alignment.to_actual(p);
                    leftovers.push(Difference { fault: Fault::Contents, at: p, actual_at, what });
                } else {
                    push(Fault::Contents, p, what);
                }
            }
        }
    }
    if opts.outside {
        for (p, i) in built(&actual) {
            if !expected.area.contains(p) {
                push(Fault::Extra, p, role::built(&actual.palette[i as usize]).to_string());
            }
        }
    }
    if opts.entities {
        for (fault, at, what) in entities(expected, &actual, opts.outside) {
            push(fault, at, what);
        }
    }
    Comparison { alignment, same, passing, groups: group(found), leftovers }
}

/// The build mirrored, then turned, with its lowest corner where it was.
pub(crate) fn turned(v: &Volume, rotation: Rotation, mirror: Mirror) -> Volume {
    let turn = |p: Pos| rotation.pos(mirror.pos(p));
    let low = Area::new(turn(v.area.min), turn(v.area.max)).min;
    let to = |p: Pos| turn(p) - low + v.area.min;
    let palette: Vec<BlockState> = v.palette.iter().map(|s| rotate_state(&mirror_state(s, mirror), rotation)).collect();
    let mut out = Volume::new(Area::new(to(v.area.min), to(v.area.max)));
    for (p, &i) in v.area.iter().zip(&v.blocks).filter(|(_, i)| !v.palette[**i as usize].is_air()) {
        out.set(to(p), palette[i as usize].clone());
    }
    out.block_entities = v.block_entities.iter().map(|(p, n)| (to(*p), n.clone())).collect();
    for e in &v.entities {
        let cell = Pos::new(e.pos[0].floor() as i32, e.pos[1].floor() as i32, e.pos[2].floor() as i32);
        // Where in its block it stands turns about the block's middle.
        let (x, z) = (e.pos[0] - cell.x as f64 - 0.5, e.pos[2] - cell.z as f64 - 0.5);
        let x = if mirror == Mirror::X { -x } else { x };
        let z = if mirror == Mirror::Z { -z } else { z };
        let (x, z) = match rotation {
            Rotation::None => (x, z),
            Rotation::Cw90 => (-z, x),
            Rotation::Cw180 => (-x, -z),
            Rotation::Ccw90 => (z, -x),
        };
        let at = to(cell);
        let mut e = e.clone();
        e.pos = [at.x as f64 + 0.5 + x, e.pos[1], at.z as f64 + 0.5 + z];
        out.entities.push(e);
    }
    out
}

/// Finds the turn and move that lay `actual` over `expected` with the most blocks the same.
///
/// Blocks of the same kind vote for the move between them, the rarest kinds first; the moves with
/// the most votes are then tried on every block. Each kind of block counts as much as any other, or
/// half a floor would fit best inside the ground it stands on, and between moves that fit alike the
/// one with the least standing where nothing should is taken. Ties go to the build as it lies.
fn align(expected: &Volume, solid: &[(Pos, u32)], actual: &Volume, opts: &Options) -> (Volume, Alignment) {
    let empty: Vec<(Pos, u32)> = expected
        .area
        .iter()
        .zip(expected.blocks.iter().copied())
        .filter(|(_, e)| role::is_unbuilt(&expected.palette[*e as usize]))
        .collect();
    let mut kinds: HashMap<&str, usize> = HashMap::new();
    let name = |e: u32| expected.palette[e as usize].name.as_str();
    solid.iter().for_each(|&(_, e)| *kinds.entry(name(e)).or_default() += 1);
    let share: HashMap<u32, f64> = solid.iter().map(|&(_, e)| (e, 1.0 / kinds[name(e)] as f64)).collect();
    let mut best: Option<(f64, Volume, Alignment)> = None;
    let perfect = kinds.len() as f64 * FITS;
    let mirrors: &[Mirror] = if opts.mirror { &[Mirror::None, Mirror::X] } else { &[Mirror::None] };
    for &mirror in mirrors {
        if mirror != Mirror::None && best.as_ref().is_some_and(|b| b.0 >= perfect * 0.95) {
            break;
        }
        for rotation in [Rotation::None, Rotation::Cw90, Rotation::Cw180, Rotation::Ccw90] {
            let laid = turned(actual, rotation, mirror);
            let mut top: Option<(f64, Pos)> = None;
            let mut verdicts = Verdicts::new(expected, &laid);
            for shift in moves(expected, solid, &laid) {
                let mut score = score(&mut verdicts, solid, &share, shift);
                // Extra blocks only take from the score, so they are counted for the leader alone.
                let least = top.map_or(f64::MIN, |t| t.0).max(best.as_ref().map_or(f64::MIN, |b| b.0));
                if score > least + HAIR {
                    score -= crowd(&mut verdicts, &empty, solid.len(), shift);
                }
                if top.is_none_or(|t| score > t.0 + HAIR) {
                    top = Some((score, shift));
                }
                if score >= perfect - HAIR {
                    break;
                }
            }
            let Some((score, shift)) = top else { continue };
            if best.as_ref().is_none_or(|b| score > b.0 + HAIR) {
                best = Some((score, laid, Alignment { mirror, rotation, shift, from: actual.area }));
            }
            if score >= perfect - HAIR {
                break;
            }
        }
    }
    let (_, laid, alignment) = best.expect("at least one turn is tried");
    (laid, alignment)
}

const FITS: f64 = 3.0;

/// Sums that differ by less are the same.
const HAIR: f64 = 1.0e-9;

/// How well the blocks fit, each counted by its `share` of its kind.
fn score(verdicts: &mut Verdicts, solid: &[(Pos, u32)], share: &HashMap<u32, f64>, shift: Pos) -> f64 {
    solid
        .iter()
        .map(|&(p, e)| {
            let fit = match verdicts.at(e, p - shift) {
                None | Some((Fault::Passing, _)) => FITS,
                Some((Fault::Turned | Fault::Set, _)) => 1.0,
                _ => -1.0,
            };
            fit * share[&e]
        })
        .sum()
}

/// How much stands in the way where the expected build of `built` blocks has none: nothing at 0,
/// and never as much as 1, since a build in a cave has rock all round.
fn crowd(verdicts: &mut Verdicts, empty: &[(Pos, u32)], built: usize, shift: Pos) -> f64 {
    let extra = |&&(p, e): &&(Pos, u32)| matches!(verdicts.at(e, p - shift), Some((Fault::Extra, _)));
    let n = empty.iter().filter(extra).count() as f64;
    n / (n + built.max(1) as f64)
}

/// The moves worth trying: none, corner to corner, then those the blocks vote for.
fn moves(expected: &Volume, solid: &[(Pos, u32)], actual: &Volume) -> Vec<Pos> {
    const PAIRS: usize = 200_000;
    const TRIED: usize = 12;
    fn by_name<'a>(v: &'a Volume, solid: &[(Pos, u32)]) -> BTreeMap<&'a str, Vec<Pos>> {
        let mut m: BTreeMap<&str, Vec<Pos>> = BTreeMap::new();
        for &(p, i) in solid {
            m.entry(&v.palette[i as usize].name).or_default().push(p);
        }
        m
    }
    let there = built(actual);
    let mut out = vec![Pos::ZERO, expected.area.min - actual.area.min];
    let corner = |s: &[(Pos, u32)]| s.iter().map(|&(p, _)| Area::point(p)).reduce(|a, b| a.union(&b)).map(|a| a.min);
    if let (Some(e), Some(a)) = (corner(solid), corner(&there)) {
        out.push(e - a);
    }
    let (e, a) = (by_name(expected, solid), by_name(actual, &there));
    let mut kinds: Vec<(&Vec<Pos>, &Vec<Pos>)> = e.iter().filter_map(|(n, ps)| Some((ps, a.get(n)?))).collect();
    kinds.sort_by_key(|(x, y)| x.len() * y.len());
    let mut votes: HashMap<Pos, f64> = HashMap::new();
    let mut left = PAIRS;
    for (x, y) in kinds {
        if left == 0 {
            break;
        }
        // Too many of a kind: a sample of the expected ones still meets its partners.
        let step = (x.len() * y.len()).div_ceil(left).max(1);
        let weight = 1.0 / x.len().max(y.len()) as f64;
        for p in x.iter().step_by(step) {
            for q in y {
                *votes.entry(*p - *q).or_default() += weight;
            }
        }
        left = left.saturating_sub(x.len().div_ceil(step) * y.len());
    }
    let mut votes: Vec<(Pos, f64)> = votes.into_iter().collect();
    votes.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    out.extend(votes.into_iter().take(TRIED).map(|v| v.0));
    let mut seen = HashSet::new();
    out.retain(|p| seen.insert(*p));
    out
}

/// Puts differences within two blocks of each other together.
fn group(found: Vec<Difference>) -> Vec<Group> {
    let mut at: HashMap<Pos, Vec<usize>> = HashMap::new();
    for (i, d) in found.iter().enumerate() {
        at.entry(d.at).or_default().push(i);
    }
    let mut taken = vec![false; found.len()];
    let mut out = Vec::new();
    for i in 0..found.len() {
        if std::mem::replace(&mut taken[i], true) {
            continue;
        }
        let mut members = vec![i];
        let mut next = 0;
        while let Some(&j) = members.get(next) {
            next += 1;
            for p in Area::point(found[j].at).grow(2).iter() {
                for &k in at.get(&p).into_iter().flatten() {
                    if !std::mem::replace(&mut taken[k], true) {
                        members.push(k);
                    }
                }
            }
        }
        members.sort();
        let area = members.iter().map(|&j| Area::point(found[j].at)).reduce(|a, b| a.union(&b)).expect("not empty");
        out.push(Group { area, differences: members.into_iter().map(|j| found[j].clone()).collect() });
    }
    out.sort_by_key(|g| std::cmp::Reverse(g.differences.len()));
    out
}

// What block entities hold.

/// Fields that say where a block entity is or what it is in the middle of.
const PASSING_FIELDS: &[&str] = &[
    "id", "x", "y", "z", "keepPacked", "TransferCooldown", "OutputSignal", "LastExecution", "SuccessCount",
    "LastOutput", "cooking_time_spent", "cooking_total_time", "lit_time_remaining", "lit_total_time", "BrewTime",
    "total_brew_time", "Fuel", "total_fuel", "speed_multiplier", "RecipesUsed", "crafting_ticks_remaining",
    "triggered", "last_interacted_slot", "last_vibration_frequency", "listener", "powered", "condition_met",
    "ticks_since_song_started", "Delay", "Items",
    // `SignsOpFlagFix` marks every sign of an older world with it.
    "allow_op_features",
];

/// An item in a slot, as it is compared and shown.
#[derive(Clone, PartialEq, Debug)]
pub struct Held {
    pub slot: i64,
    pub item: String,
    pub count: i64,
    pub components: Option<Nbt>,
}

impl std::fmt::Display for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} {}", self.count, self.item.trim_start_matches("minecraft:"))?;
        match &self.components {
            Some(c) => f.write_str(&to_snbt(c)),
            None => Ok(()),
        }
    }
}

/// One item stack as a tag holds it, in the form of any version.
pub fn held(tag: &Nbt) -> Option<Held> {
    let item = full_name(crate::text(crate::get(tag, "id"))?);
    let count = crate::int(crate::get(tag, "count").or(crate::get(tag, "Count"))).unwrap_or(1);
    let components = crate::get(tag, "components").or(crate::get(tag, "tag")).filter(|c| !blank(c)).cloned();
    Some(Held { slot: crate::int(crate::get(tag, "Slot")).unwrap_or(0), item, count, components })
}

/// The items in a container's tag, by slot.
pub fn items(tag: &Nbt) -> Vec<Held> {
    let mut out: Vec<Held> = crate::list(crate::get(tag, "Items")).iter().filter_map(held).collect();
    out.sort_by_key(|h| h.slot);
    out
}

/// Whether a value says nothing: zero, empty, or made of such values.
fn blank(v: &Nbt) -> bool {
    match v {
        Nbt::String(s) => matches!(s.as_str(), "" | "\"\"" | "{\"text\":\"\"}" | "black"),
        Nbt::List(l) => l.iter().all(blank),
        Nbt::Compound(m) => m.values().all(blank),
        Nbt::IntArray(a) => a.is_empty(),
        v => crate::float(Some(v)) == Some(0.0),
    }
}

/// Whether all that differs at `p` is a few items in a container that only stores or passes on
/// items, which the design has empty, with no comparator to read it.
fn is_left_over(expected: &Volume, p: Pos, x: Option<&Nbt>, y: Option<&Nbt>) -> bool {
    const FEW: i64 = 3;
    let state = expected.get(p);
    let id = state.short_name();
    let stores = matches!(id, "barrel" | "chest" | "trapped_chest" | "hopper") || id.ends_with("shulker_box");
    let (Some(Nbt::Compound(m)), true) = (y, stores && x.is_none_or(|x| items(x).is_empty())) else { return false };
    let n: i64 = y.map(items).unwrap_or_default().iter().map(|h| h.count).sum();
    let mut bare = m.clone();
    bare.remove("Items");
    if !(1..=FEW).contains(&n) || !contents(x, Some(&Nbt::Compound(bare))).is_empty() {
        return false;
    }
    // A comparator reads what is right behind it, or behind one block.
    let reads = |q: Pos, d: Dir| {
        expected.try_get(q).is_some_and(|c| c.is("comparator") && c.get("facing") == Some(d.opposite().name()))
    };
    ![Dir::North, Dir::East, Dir::South, Dir::West].iter().any(|&d| {
        let next = p.offset(d);
        reads(next, d) || expected.try_get(next).is_some_and(|s| !s.is_air()) && reads(next.offset(d), d)
    })
}

/// How two block entities' lasting data differ.
fn contents(expected: Option<&Nbt>, actual: Option<&Nbt>) -> Vec<String> {
    let mut out = Vec::new();
    let by_slot = |t: Option<&Nbt>| -> BTreeMap<i64, Held> {
        t.map(items).unwrap_or_default().into_iter().map(|h| (h.slot, h)).collect()
    };
    let (e, a) = (by_slot(expected), by_slot(actual));
    let slots: std::collections::BTreeSet<i64> = e.keys().chain(a.keys()).copied().collect();
    for slot in slots {
        let name = |h: Option<&Held>| h.map_or("nothing".to_string(), Held::to_string);
        if e.get(&slot) != a.get(&slot) {
            out.push(format!("slot {slot} holds {}, not {}", name(a.get(&slot)), name(e.get(&slot))));
        }
    }
    let empty = HashMap::new();
    let fields = |t: Option<&'_ Nbt>| match t {
        Some(Nbt::Compound(m)) => m.clone(),
        _ => empty.clone(),
    };
    let (e, a) = (fields(expected), fields(actual));
    let keys: std::collections::BTreeSet<&String> = e.keys().chain(a.keys()).collect();
    for key in keys.into_iter().filter(|k| !PASSING_FIELDS.contains(&k.as_str())) {
        let (x, y) = (e.get(key).filter(|v| !blank(v)), a.get(key).filter(|v| !blank(v)));
        if x != y {
            let show = |v: Option<&Nbt>| v.map_or("nothing".to_string(), to_snbt);
            out.push(format!("{key} is {}, not {}", show(y), show(x)));
        }
    }
    out
}

// Entities.

/// The kind of entity a saved tag is of, as [`Entity::id`] spells it.
pub fn entity_id(tag: &Nbt) -> Option<String> {
    crate::text(crate::get(tag, "id")).map(|id| id.trim_start_matches("minecraft:").to_string())
}

/// Pairs entities of a kind that stand within a block of each other.
fn entities(expected: &Volume, actual: &Volume, outside: bool) -> Vec<(Fault, Pos, String)> {
    let floor = |e: &Entity| Pos::new(e.pos[0].floor() as i32, e.pos[1].floor() as i32, e.pos[2].floor() as i32);
    // Things dropped and flying about are no part of a build.
    let part = |e: &&Entity| !matches!(e.id.as_str(), "item" | "experience_orb" | "player" | "arrow");
    let dist = |a: &Entity, b: &Entity| (0..3).map(|k| (a.pos[k] - b.pos[k]).powi(2)).sum::<f64>();
    let mut left: Vec<&Entity> = actual.entities.iter().filter(part).collect();
    let mut out = Vec::new();
    for e in expected.entities.iter().filter(part) {
        let near = left.iter().enumerate().filter(|(_, a)| a.id == e.id).map(|(i, a)| (i, dist(e, a)));
        let Some((i, _)) = near.filter(|n| n.1 <= 1.0).min_by(|a, b| a.1.total_cmp(&b.1)) else {
            out.push((Fault::Missing, floor(e), format!("entity {}", e.id)));
            continue;
        };
        let a = left.remove(i);
        if let (Some(x), Some(y)) = (&e.nbt, &a.nbt) {
            let item = |t: &Nbt| crate::get(t, "Item").and_then(held).map(|h| h.to_string());
            if item(x) != item(y) {
                let name = |h: Option<String>| h.unwrap_or("nothing".into());
                let what = format!("{} holds {}, not {}", e.id, name(item(y)), name(item(x)));
                out.push((Fault::Contents, floor(e), what));
            }
            let slots = |t: &Nbt| items(t);
            if slots(x) != slots(y) {
                out.push((Fault::Contents, floor(e), format!("{} holds other items", e.id)));
            }
        }
    }
    for e in left {
        if outside || expected.area.contains(floor(e)) {
            out.push((Fault::Extra, floor(e), format!("entity {}", e.id)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rdk_core::nbt::from_snbt;

    fn s(t: &str) -> BlockState {
        BlockState::parse(t).unwrap()
    }

    /// A little machine that no turn maps onto itself.
    fn machine() -> Volume {
        let mut v = Volume::new(Area::new(Pos::ZERO, Pos::new(6, 3, 4)));
        for x in 0..7 {
            for z in 0..5 {
                v.set(Pos::new(x, 0, z), s("stone"));
            }
        }
        for (p, t) in [
            ((0, 1, 0), "lever[face=floor,facing=north,powered=false]"),
            ((1, 1, 0), "redstone_wire[east=side,north=none,power=0,south=none,west=side]"),
            ((2, 1, 0), "repeater[delay=3,facing=west,locked=false,powered=false]"),
            ((3, 1, 0), "sticky_piston[extended=false,facing=east]"),
            ((4, 1, 0), "slime_block"),
            ((2, 1, 3), "hopper[enabled=true,facing=down]"),
            ((5, 1, 4), "observer[facing=north,powered=false]"),
            ((5, 2, 4), "oak_stairs[facing=south,half=top,shape=straight,waterlogged=false]"),
        ] {
            v.set(Pos::new(p.0, p.1, p.2), s(t));
        }
        let tag = from_snbt(r#"{id:"minecraft:hopper",TransferCooldown:4,Items:[{Slot:0b,id:"minecraft:dirt",count:41}]}"#);
        v.block_entities.insert(Pos::new(2, 1, 3), tag.unwrap());
        v
    }

    #[test]
    fn power_is_left_out_unless_asked_for() {
        let a = machine();
        let mut b = a.clone();
        b.set(Pos::new(1, 1, 0), s("redstone_wire[east=side,north=none,power=15,south=none,west=side]"));
        b.set(Pos::new(3, 1, 0), s("sticky_piston[extended=true,facing=east]"));
        let c = compare(&a, &b, &Options::default());
        assert!(c.is_same(), "{}", c.text(9));
        assert_eq!(c.passing, 2);
        let c = compare(&a, &b, &Options { passing: true, ..Options::default() });
        assert_eq!(c.count(Fault::Passing), 2);
    }

    #[test]
    fn every_kind_of_fault_is_told_apart() {
        let a = machine();
        let mut b = a.clone();
        b.set(Pos::new(0, 0, 4), BlockState::air());
        b.set(Pos::new(0, 3, 4), s("dirt"));
        b.set(Pos::new(4, 1, 0), s("honey_block"));
        b.set(Pos::new(5, 1, 4), s("observer[facing=south,powered=false]"));
        b.set(Pos::new(2, 1, 0), s("repeater[delay=1,facing=west,locked=false,powered=false]"));
        let tag = from_snbt(r#"{id:"minecraft:hopper",Items:[{Slot:0b,id:"minecraft:dirt",count:40}]}"#).unwrap();
        b.block_entities.insert(Pos::new(2, 1, 3), tag);
        let c = compare(&a, &b, &Options::default());
        let mut found: Vec<_> = c.differences().map(|d| (d.at, d.fault, d.what.as_str())).collect();
        found.sort_by_key(|f| f.1);
        assert_eq!(
            found,
            [
                (Pos::new(0, 0, 4), Fault::Missing, "stone"),
                (Pos::new(0, 3, 4), Fault::Extra, "dirt"),
                (Pos::new(4, 1, 0), Fault::Wrong, "honey_block, not slime_block"),
                (Pos::new(5, 1, 4), Fault::Turned, "observer: facing south, not north"),
                (Pos::new(2, 1, 0), Fault::Set, "repeater: delay 1, not 3"),
                (Pos::new(2, 1, 3), Fault::Contents, "hopper: slot 0 holds 40 dirt, not 41 dirt"),
            ]
        );
    }

    #[test]
    fn a_moved_and_turned_build_is_laid_over() {
        let a = machine();
        for (rotation, mirror) in
            [(Rotation::Cw90, Mirror::None), (Rotation::Cw180, Mirror::None), (Rotation::Ccw90, Mirror::X)]
        {
            let mut b = turned(&a, rotation, mirror).moved_to(Pos::new(100, 64, -30));
            // One block of it is wrong, and a world has ground around it.
            let at = b.solid().find(|(_, s)| s.is("slime_block")).unwrap().0;
            b.set(at, s("honey_block"));
            let mut world = Volume::new(b.area.grow(5));
            for p in world.area.iter().filter(|p| p.y == b.area.min.y - 1).collect::<Vec<_>>() {
                world.set(p, s("grass_block"));
            }
            world.paste(&b);
            let c = compare(&a, &world, &Options { mirror: true, ..Options::in_world() });
            let found: Vec<_> = c.differences().map(|d| (d.at, d.actual_at, d.fault)).collect();
            assert_eq!(found, [(Pos::new(4, 1, 0), at, Fault::Wrong)], "{rotation:?} {mirror:?}\n{}", c.text(9));
        }
    }

    /// Half a floor with a part or two on it, on ground of the same stone: the whole floor would be
    /// there a little deeper.
    #[test]
    fn a_floor_is_not_looked_for_inside_the_ground() {
        let mut a = Volume::new(Area::new(Pos::ZERO, Pos::new(5, 2, 5)));
        for p in a.area.iter().filter(|p| p.y == 0).collect::<Vec<_>>() {
            a.set(p, s("stone"));
        }
        a.set(Pos::new(1, 1, 1), s("hopper[enabled=true,facing=down]"));
        a.set(Pos::new(3, 1, 2), s("observer[facing=north,powered=false]"));
        let mut world = Volume::new(Area::new(Pos::new(-6, -8, -6), Pos::new(14, 6, 12)));
        for p in world.area.iter().filter(|p| p.y < -1).collect::<Vec<_>>() {
            world.set(p, s("stone"));
        }
        for (p, state) in a.solid().filter(|(p, _)| p.y > 0 || p.x > 2) {
            world.set(p + Pos::new(1, 0, 1), state.clone());
        }
        let c = compare(&a, &world, &Options::in_world());
        assert_eq!((c.alignment.rotation, c.alignment.shift), (Rotation::None, Pos::new(-1, 0, -1)), "{}", c.text(9));
        assert_eq!((c.count(Fault::Missing), c.differences().count()), (18, 18), "{}", c.text(9));
    }

    /// Of two places that fit alike the free one is meant, though the other is found first.
    #[test]
    fn a_place_with_nothing_in_the_way_is_preferred() {
        let mut a = Volume::new(Area::new(Pos::ZERO, Pos::new(2, 2, 2)));
        (0..3).for_each(|x| a.set(Pos::new(x, 0, 0), s("stone")));
        let mut b = Volume::new(Area::new(Pos::ZERO, Pos::new(20, 2, 2)));
        for x in 0..3 {
            b.set(Pos::new(x, 0, 0), s("stone"));
            b.set(Pos::new(x, 1, 0), s("glass"));
            b.set(Pos::new(x + 12, 0, 0), s("stone"));
        }
        let c = compare(&a, &b, &Options::in_world());
        assert!(c.is_same(), "{}", c.text(9));
        assert_eq!(c.alignment.shift, Pos::new(-12, 0, 0));
    }

    #[test]
    fn water_that_runs_there_is_no_block() {
        let passing = |x: &str, y: &str| compare_states(&s(x), &s(y)).map(|f| f.0);
        assert_eq!(passing("air", "water[level=3]"), Some(Fault::Passing));
        assert_eq!(passing("water[level=2]", "water[level=5]"), Some(Fault::Passing));
        assert_eq!(passing("cave_air", "air"), None);
        assert_eq!(passing("water[level=0]", "air"), Some(Fault::Missing));
        // It is a source all the same.
        assert_eq!(passing("water[level=0]", "bubble_column[drag=true]"), None);
    }

    #[test]
    fn an_item_left_over_is_no_difference_unless_something_reads_it() {
        let build = |items: &str, comparator: &str| {
            let mut v = Volume::new(Area::new(Pos::ZERO, Pos::new(3, 0, 0)));
            v.set(Pos::ZERO, s("barrel[facing=up,open=false]"));
            v.set(Pos::new(1, 0, 0), s("stone"));
            v.set(Pos::new(2, 0, 0), s(comparator));
            v.block_entities.insert(Pos::ZERO, from_snbt(&format!("{{Items:[{items}]}}")).unwrap());
            v
        };
        let (reads, away) = ("comparator[facing=west]", "comparator[facing=east]");
        let few = r#"{Slot:0b,id:"minecraft:dirt",count:3}"#;
        let many = r#"{Slot:0b,id:"minecraft:dirt",count:4}"#;
        let told = |was: &str, now: &str, comparator: &str| {
            let c = compare(&build(was, comparator), &build(now, comparator), &Options::default());
            assert_eq!(c.leftovers.len() + c.count(Fault::Contents), 1, "{}", c.text(9));
            assert_eq!(c.is_same(), c.text(9).contains("harmless, take it out: barrel: slot 0 holds"));
            c.is_same()
        };
        assert!(told("", few, away));
        assert!(!told("", few, reads), "the comparator reads it");
        assert!(!told("", many, away), "that is more than what building leaves");
        assert!(!told(few, "", away), "the design has it there");
    }

    #[test]
    fn an_entity_turns_with_its_block() {
        let mut v = Volume::new(Area::new(Pos::ZERO, Pos::new(1, 0, 0)));
        v.entities.push(Entity { id: "armor_stand".into(), pos: [0.75, 0.0, 0.625], uuid: None, nbt: None });
        let at = |r, m| turned(&v, r, m).entities[0].pos;
        assert_eq!(at(Rotation::None, Mirror::None), [0.75, 0.0, 0.625]);
        assert_eq!(at(Rotation::Cw90, Mirror::None), [0.375, 0.0, 0.75]);
        assert_eq!(at(Rotation::Cw180, Mirror::None), [1.25, 0.0, 0.375]);
        assert_eq!(at(Rotation::Ccw90, Mirror::None), [0.625, 0.0, 1.25]);
        assert_eq!(at(Rotation::None, Mirror::X), [1.25, 0.0, 0.625]);
        assert_eq!(at(Rotation::None, Mirror::Z), [0.75, 0.0, 0.375]);
    }

    #[test]
    fn a_mirrored_build_is_another_unless_asked_for() {
        let a = machine();
        let b = turned(&a, Rotation::None, Mirror::X);
        assert!(!compare(&a, &b, &Options::default()).is_same());
        let c = compare(&a, &b, &Options { mirror: true, ..Options::default() });
        assert!(c.is_same() && c.alignment.mirror == Mirror::X, "{}", c.text(9));
    }

    #[test]
    fn counts_are_read_from_files_of_any_version() {
        let old = from_snbt(r#"{Slot:2b,id:"minecraft:dirt",Count:17b}"#).unwrap();
        let new = from_snbt(r#"{Slot:2b,id:"minecraft:dirt",count:17}"#).unwrap();
        assert_eq!(held(&old), held(&new));
        assert_eq!(held(&old).unwrap().count, 17);
    }

    /// Among many of the same, the row that has no extra at either end is the right one.
    #[test]
    fn repeating_parts_are_laid_over_at_their_ends() {
        let row = |n: i32, at: i32| {
            let mut v = Volume::new(Area::new(Pos::new(at, 0, 0), Pos::new(at + n * 2 - 1, 1, 0)));
            for i in 0..n {
                v.set(Pos::new(at + i * 2, 0, 0), s("stone"));
                v.set(Pos::new(at + i * 2, 1, 0), s("repeater[delay=1,facing=west,locked=false,powered=false]"));
                v.set(Pos::new(at + i * 2 + 1, 0, 0), s("glass"));
            }
            v
        };
        let c = compare(&row(8, 0), &row(8, 5), &Options::default());
        assert!(c.is_same(), "{}", c.text(9));
        assert_eq!(c.alignment.shift, Pos::new(-5, 0, 0));
        // Of a longer row, as much as there can be fits, and the rest is extra.
        let c = compare(&row(8, 0), &row(10, 5), &Options::default());
        assert_eq!((c.same, c.count(Fault::Extra), c.differences().count()), (24, 6, 6), "{}", c.text(9));
        let c = compare(&row(10, 0), &row(8, 5), &Options::default());
        assert_eq!((c.same, c.count(Fault::Missing), c.differences().count()), (24, 6, 6), "{}", c.text(9));
    }

    #[test]
    fn next_to_nothing_can_be_compared() {
        let none = Volume::new(Area::new(Pos::ZERO, Pos::new(2, 2, 2)));
        assert!(compare(&none, &none, &Options::default()).is_same());
        let a = machine();
        let c = compare(&a, &none, &Options::default());
        assert_eq!((c.same, c.count(Fault::Missing)), (0, a.count_solid()));
        let c = compare(&none, &a, &Options::default());
        assert_eq!((c.same, c.count(Fault::Extra)), (0, a.count_solid()));
        // A single block is found wherever it is, and however it is turned.
        let one = |p: Pos, t: &str| {
            let mut v = Volume::new(Area::new(Pos::new(-9, 0, -9), Pos::new(9, 3, 9)));
            v.set(p, s(t));
            v
        };
        let a = one(Pos::ZERO, "observer[facing=north,powered=false]");
        let c = compare(&a, &one(Pos::new(4, 2, -3), "observer[facing=east,powered=false]"), &Options::default());
        assert!(c.is_same(), "{}", c.text(9));
        assert_eq!(c.alignment.rotation, Rotation::Ccw90);
        // Where it belongs it is not turned to fit, as it is there.
        let c = compare(&a, &a, &Options::default());
        assert!(c.is_same() && c.alignment.is_identity());
        // No turn makes one that looks up look north.
        let c = compare(&a, &one(Pos::ZERO, "observer[facing=up,powered=false]"), &Options::default());
        assert_eq!(c.count(Fault::Turned), 1, "{}", c.text(9));
    }

    #[test]
    fn a_frame_turned_with_its_wall_is_the_same_frame() {
        let mut a = machine();
        let frame = |item: &str| {
            let nbt = from_snbt(&format!(r#"{{Item:{{id:"minecraft:{item}",count:1}}}}"#)).ok();
            Entity { id: "item_frame".into(), pos: [5.5, 1.5, 3.03], uuid: None, nbt }
        };
        a.entities.push(frame("clock"));
        let b = turned(&a, Rotation::Cw90, Mirror::None);
        let c = compare(&a, &b, &Options::default());
        assert!(c.is_same(), "{}", c.text(9));
        a.entities[0] = frame("compass");
        let c = compare(&a, &b, &Options::default());
        assert_eq!(c.count(Fault::Contents), 1, "{}", c.text(9));
        a.entities.clear();
        assert_eq!(compare(&a, &b, &Options::default()).count(Fault::Extra), 1);
    }

    #[test]
    fn differences_close_together_are_told_once() {
        let a = machine();
        let mut b = a.clone();
        for x in 0..5 {
            b.set(Pos::new(x, 0, 2), BlockState::air());
        }
        b.set(Pos::new(6, 3, 4), s("dirt"));
        let text = compare(&a, &b, &Options::default()).text(9);
        assert!(text.contains("6 differences in 2 places"), "{text}");
        assert!(text.contains("missing: 5 x stone at all of 0 0 2 to 4 0 2"), "{text}");
        // One block between two is still close, two are not, and the most come first.
        let apart = |x: i32| {
            let mut b = a.clone();
            [0, x, x + 1].iter().for_each(|&x| b.set(Pos::new(x, 0, 2), BlockState::air()));
            compare(&a, &b, &Options::default()).groups.iter().map(|g| g.differences.len()).collect::<Vec<_>>()
        };
        assert_eq!(apart(2), [3]);
        assert_eq!(apart(3), [2, 1]);
    }

    #[test]
    fn dust_left_as_a_dot_is_a_setting() {
        let dot = s("redstone_wire[east=none,north=none,power=0,south=none,west=none]");
        let cross = s("redstone_wire[east=side,north=side,power=0,south=side,west=side]");
        let line = s("redstone_wire[east=side,north=none,power=0,south=none,west=side]");
        assert_eq!(compare_states(&dot, &cross).unwrap().0, Fault::Set);
        assert_eq!(compare_states(&line, &cross).unwrap().0, Fault::Passing);
    }
}

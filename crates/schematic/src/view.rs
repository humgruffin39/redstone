//! Showing a build as text: one map per layer, with a legend.
//!
//! Each block is a symbol, then an arrow when it was put some way round: `^` north, `v` south,
//! `<` west, `>` east, `u` up and `d` down.

use rdk_core::role::{self, Role};
use rdk_core::{Area, Axis, BlockState, Dir, Pos, Volume};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;

/// How to show a build.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// The way to slice: `None` or `Y` for layers seen from above, `X` and `Z` for sections seen
    /// from the east and from the south.
    pub axis: Option<Axis>,
    /// Tell powered from unpowered and lit from unlit, which are otherwise left out.
    pub passing: bool,
    /// Show only these places, and of the layers only those that have any; the other blocks near
    /// them show as `:`.
    pub only: Option<HashSet<Pos>>,
}

/// The way a block points, for its arrow.
pub(crate) fn arrow(s: &BlockState) -> Option<Dir> {
    if let Some(f) = s.get("face").filter(|f| *f != "wall") {
        // A lever on a floor or a ceiling: what it hangs on matters more than its handle.
        return Some(if f == "floor" { Dir::Up } else { Dir::Down });
    }
    if let Some(f) = s.get("facing").and_then(Dir::parse) {
        return Some(f);
    }
    if let Some(o) = s.get("orientation") {
        return Dir::parse(o.split('_').next()?);
    }
    let shape = s.get("shape")?;
    Dir::parse(shape.strip_prefix("ascending_")?)
}

pub(crate) fn arrow_char(d: Dir) -> char {
    match d {
        Dir::Down => 'd',
        Dir::Up => 'u',
        Dir::North => '^',
        Dir::South => 'v',
        Dir::West => '<',
        Dir::East => '>',
    }
}

/// What the legend tells apart: the state as built, without what its arrow says.
fn key(s: &BlockState, passing: bool) -> BlockState {
    let mut k = s.clone();
    let arrowed = arrow(s).is_some();
    k.props.retain(|(name, value)| match role::role(s, name) {
        // A face of the wall is what the arrow shows then; the rest is told in words.
        Role::Turned => !(arrowed && (name == "facing" && s.get("face").is_none_or(|f| f == "wall"))),
        Role::Set => !(name == "waterlogged" && value == "false"),
        Role::Passing => passing && !matches!(value.as_str(), "false" | "0"),
        Role::Shaped => false,
    });
    k
}

/// The symbols of the blocks people know them by, tried first.
const KNOWN: &[(&str, char)] = &[
    ("redstone_wire", '+'),
    ("repeater", 'R'),
    ("comparator", 'C'),
    ("redstone_torch", 'i'),
    ("redstone_wall_torch", 'j'),
    ("redstone_block", 'B'),
    ("redstone_lamp", 'L'),
    ("lever", 'l'),
    ("observer", 'O'),
    ("piston", 'P'),
    ("sticky_piston", 'S'),
    ("piston_head", '='),
    ("moving_piston", '%'),
    ("slime_block", 's'),
    ("honey_block", 'h'),
    ("hopper", 'H'),
    ("dropper", 'D'),
    ("dispenser", 'E'),
    ("chest", 'c'),
    ("trapped_chest", 't'),
    ("barrel", 'b'),
    ("water", '~'),
    ("lava", '&'),
    ("tnt", 'T'),
    ("rail", 'r'),
    ("powered_rail", 'p'),
    ("note_block", 'n'),
    ("glass", 'g'),
    ("stone", '#'),
    ("obsidian", '@'),
];

/// The rest, in the order they are given out. `.`, `:` and `!` mean no block, a block not shown
/// and a block that is gone.
const SPARE: &str = "#ABDEFGIJKMNQUVWXYZaefkmoqwxyz0123456789@$%&*?/|()[]{};HLOPRSTCbcdghijlnprstuv";

/// The symbols given to the blocks of one build.
pub struct Legend {
    symbols: HashMap<BlockState, String>,
    /// In the order they were given: symbol, state and how many there are.
    pub entries: Vec<(String, BlockState, usize)>,
    passing: bool,
}

impl Legend {
    /// Gives each kind of block in `v` a symbol, the most common first.
    pub fn new(v: &Volume, passing: bool) -> Legend {
        Legend::of(v.counts().iter().map(|(s, n)| (s, *n)), passing)
    }

    fn of<'a>(states: impl Iterator<Item = (&'a BlockState, usize)>, passing: bool) -> Legend {
        let mut counts: BTreeMap<BlockState, usize> = BTreeMap::new();
        for (s, n) in states {
            *counts.entry(key(s, passing)).or_default() += n;
        }
        let mut kinds: Vec<(BlockState, usize)> = counts.into_iter().collect();
        kinds.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let mut used: HashSet<String> = HashSet::new();
        let mut given: Vec<Option<String>> = vec![None; kinds.len()];
        // A block's own symbol goes to its most common setting; a rarer one takes a spare.
        for (i, (s, _)) in kinds.iter().enumerate() {
            if let Some(&(_, c)) = KNOWN.iter().find(|(n, _)| *n == s.short_name())
                && used.insert(c.to_string())
            {
                given[i] = Some(c.to_string());
            }
        }
        let singles: Vec<String> = SPARE.chars().map(|c| c.to_string()).collect();
        let pairs = ('a'..='z').flat_map(|a| ('a'..='z').map(move |b| format!("{a}{b}")));
        let mut spare = singles.into_iter().chain(pairs);
        for g in given.iter_mut().filter(|g| g.is_none()) {
            *g = spare.by_ref().find(|c| used.insert(c.clone()));
        }
        let entries: Vec<(String, BlockState, usize)> =
            kinds.into_iter().zip(given).map(|((s, n), g)| (g.unwrap_or_else(|| "??".into()), s, n)).collect();
        let symbols = entries.iter().map(|(c, s, _)| (s.clone(), c.clone())).collect();
        Legend { symbols, entries, passing }
    }

    pub fn symbol(&self, s: &BlockState) -> &str {
        self.symbols.get(&key(s, self.passing)).map_or("?", String::as_str)
    }

    fn width(&self) -> usize {
        self.entries.iter().map(|e| e.0.len()).max().unwrap_or(1)
    }

    /// One line per symbol.
    pub fn text(&self) -> String {
        let w = self.width();
        self.entries.iter().map(|(c, s, n)| format!("{c:w$}  {s} x{n}\n")).collect()
    }
}

/// How a slice lies on the page: which way its columns and rows run.
pub(crate) struct Page {
    pub axis: Axis,
    /// The coordinate along the page's width and height, with the first row at the top.
    pub columns: Vec<i32>,
    pub rows: Vec<i32>,
    pub across: char,
    pub down: char,
}

impl Page {
    pub fn new(area: Area, axis: Axis) -> Page {
        let (a, b) = (area.min, area.max);
        let up = |lo: i32, hi: i32| (lo..=hi).collect::<Vec<_>>();
        let down = |lo: i32, hi: i32| (lo..=hi).rev().collect::<Vec<_>>();
        match axis {
            Axis::Y => Page { axis, columns: up(a.x, b.x), rows: up(a.z, b.z), across: 'x', down: 'z' },
            Axis::Z => Page { axis, columns: up(a.x, b.x), rows: down(a.y, b.y), across: 'x', down: 'y' },
            // Seen from the east, north is on the right.
            Axis::X => Page { axis, columns: down(a.z, b.z), rows: down(a.y, b.y), across: 'z', down: 'y' },
        }
    }

    pub fn at(&self, slice: i32, column: i32, row: i32) -> Pos {
        match self.axis {
            Axis::Y => Pos::new(column, slice, row),
            Axis::Z => Pos::new(column, row, slice),
            Axis::X => Pos::new(slice, row, column),
        }
    }

    /// How an arrow of direction `d` looks on the page: as a compass would show it, `^` being up
    /// the page. `u` is toward the viewer and `d` away.
    pub fn arrow(&self, d: Dir) -> char {
        if self.axis == Axis::Y {
            return arrow_char(d);
        }
        let (right, toward) =
            if self.axis == Axis::Z { (Dir::East, Dir::South) } else { (Dir::North, Dir::East) };
        match d {
            Dir::Up => '^',
            Dir::Down => 'v',
            d if d == right => '>',
            d if d == right.opposite() => '<',
            d if d == toward => 'u',
            _ => 'd',
        }
    }
}

pub(crate) fn slices(area: Area, axis: Axis) -> std::ops::RangeInclusive<i32> {
    match axis {
        Axis::X => area.min.x..=area.max.x,
        Axis::Y => area.min.y..=area.max.y,
        Axis::Z => area.min.z..=area.max.z,
    }
}

/// The build as text: every layer from the bottom up, alike ones once and without the empty rows
/// around it, then the legend.
pub fn layers(v: &Volume, opts: &Options) -> String {
    let axis = opts.axis.unwrap_or(Axis::Y);
    let area = match &opts.only {
        None => v.bounds(),
        Some(only) => only.iter().map(|&p| Area::point(p)).reduce(|a, b| a.union(&b)),
    };
    let Some(area) = area else { return "nothing to show\n".to_string() };
    // A block more on each side shows where the places asked about are.
    let area = if opts.only.is_some() { clip(area.grow(1), v.area) } else { area };
    let shown = |p: Pos| opts.only.as_ref().is_none_or(|o| o.contains(&p));
    let states = v.solid().filter(|(p, _)| shown(*p)).map(|(_, s)| (s, 1));
    let legend = Legend::of(states, opts.passing);
    let ends = |c: &[i32]| format!("{}..{}", c[0], c[c.len() - 1]);
    let mut out = String::new();
    let mut last: Option<(i32, i32, String)> = None;
    let name = ['x', 'y', 'z'][axis as usize];
    let mut flush = |last: &mut Option<(i32, i32, String)>| {
        if let Some((from, to, map)) = last.take() {
            let range = if from == to { format!("{from}") } else { format!("{from}..{to}, all alike") };
            write!(out, "{name}={range}").unwrap();
            out.push_str(if map.is_empty() { ": no blocks\n" } else { &map });
        }
    };
    for slice in slices(area, axis) {
        if opts.only.as_ref().is_some_and(|o| !o.iter().any(|p| slices(Area::point(*p), axis).contains(&slice))) {
            continue;
        }
        let mut page = Page::new(area, axis);
        if opts.only.is_none() {
            // Rows with no block before the first that has one and after the last say nothing.
            let bare = |row: &i32| {
                page.columns.iter().all(|c| v.try_get(page.at(slice, *c, *row)).is_none_or(BlockState::is_air))
            };
            let (first, last) = (page.rows.iter().position(|r| !bare(r)), page.rows.iter().rposition(|r| !bare(r)));
            page.rows = match (first, last) {
                (Some(a), Some(b)) => page.rows[a..=b].to_vec(),
                _ => Vec::new(),
            };
        }
        let map = match page.rows.is_empty() {
            true => String::new(),
            false => {
                let span =
                    format!(" ({} {} right, {} {} down)\n", page.across, ends(&page.columns), page.down, ends(&page.rows));
                span + &map(v, &page, slice, &legend, &shown, opts.only.is_some())
            }
        };
        match &mut last {
            Some((_, to, m)) if *m == map && *to == slice - 1 => *to = slice,
            _ => {
                flush(&mut last);
                last = Some((slice, slice, map));
            }
        }
    }
    flush(&mut last);
    let about = match axis {
        Axis::Y => "seen from above, north up",
        Axis::Z => "seen from the south, up is up",
        Axis::X => "seen from the east, up is up",
    };
    writeln!(out, "{about}").unwrap();
    let toward = if axis == Axis::Y { "u up, d down" } else { "u toward you, d away" };
    writeln!(out, "after a symbol: ^ v < > the way it faces on the page, {toward}").unwrap();
    if legend.entries.iter().any(|(_, s, _)| matches!(s.short_name(), "repeater" | "comparator" | "observer")) {
        out.push_str("a repeater or comparator faces its input and gives power behind it; an observer faces what it watches\n");
    }
    out.push_str(".  no block\n");
    if opts.only.is_some() {
        out.push_str(":  a block that is not asked about\n!  no block here any more\n");
    }
    out + &legend.text()
}

/// `area` without what lies outside `within`, or all of it when nothing would be left.
fn clip(area: Area, within: Area) -> Area {
    let (a, b, w) = (area.min, area.max, within);
    let min = Pos::new(a.x.max(w.min.x), a.y.max(w.min.y), a.z.max(w.min.z));
    let max = Pos::new(b.x.min(w.max.x), b.y.min(w.max.y), b.z.min(w.max.z));
    if min.x > max.x || min.y > max.y || min.z > max.z { area } else { Area { min, max } }
}

/// One slice. `gone` marks the places asked about that hold nothing.
fn map(v: &Volume, page: &Page, slice: i32, legend: &Legend, shown: &impl Fn(Pos) -> bool, gone: bool) -> String {
    let mut out = String::new();
    let w = legend.width();
    let label = page.rows.iter().map(|r| r.to_string().len()).max().unwrap_or(1);
    write!(out, "{:label$} ", "").unwrap();
    for c in &page.columns {
        write!(out, "{:<1$}", c.abs() % 10, w + 1).unwrap();
    }
    trim(&mut out);
    for &row in &page.rows {
        write!(out, "{row:label$} ").unwrap();
        for &column in &page.columns {
            let p = page.at(slice, column, row);
            let s = v.try_get(p).filter(|s| !s.is_air());
            let cell = match (s, shown(p)) {
                (None, true) if gone => "!".to_string(),
                (None, _) => ".".to_string(),
                (Some(_), false) => ":".to_string(),
                (Some(s), true) => {
                    let mut c = legend.symbol(s).to_string();
                    c.extend(arrow(s).map(|d| page.arrow(d)));
                    c
                }
            };
            write!(out, "{:<1$}", cell, w + 1).unwrap();
        }
        trim(&mut out);
    }
    out
}

/// Ends the line without the spaces before its end.
fn trim(out: &mut String) {
    out.truncate(out.trim_end_matches(' ').len());
    out.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volume(blocks: &[((i32, i32, i32), &str)]) -> Volume {
        let mut v = Volume::new(Area::new(Pos::ZERO, Pos::new(3, 2, 1)));
        for &((x, y, z), s) in blocks {
            v.set(Pos::new(x, y, z), BlockState::parse(s).unwrap());
        }
        v
    }

    fn sample() -> Volume {
        volume(&[
            ((0, 0, 0), "stone"),
            ((1, 0, 0), "stone"),
            ((2, 0, 0), "stone"),
            ((0, 1, 0), "redstone_wire[east=side,north=none,power=7,south=none,west=side]"),
            ((1, 1, 0), "repeater[delay=1,facing=west,locked=false,powered=true]"),
            ((2, 1, 0), "repeater[delay=4,facing=west,locked=false,powered=false]"),
            ((3, 1, 1), "observer[facing=up,powered=false]"),
        ])
    }

    #[test]
    fn a_layer_reads_as_a_map() {
        let text = layers(&sample(), &Options::default());
        let want = "\
y=0 (x 0..3 right, z 0..0 down)
  0 1 2 3
0 # # # .
y=1 (x 0..3 right, z 0..1 down)
  0 1 2 3
0 + R<A<.
1 . . . Ou
";
        assert!(text.starts_with(want), "{text}");
        assert!(text.contains("R  repeater[delay=1] x1\n"), "{text}");
        assert!(text.contains("A  repeater[delay=4] x1\n"), "{text}");
    }

    #[test]
    fn power_is_shown_when_asked_for() {
        let text = layers(&sample(), &Options { passing: true, ..Options::default() });
        assert!(text.contains("redstone_wire[power=7] x1\n"), "{text}");
        assert!(text.contains("repeater[delay=1,powered=true] x1\n"), "{text}");
    }

    #[test]
    fn a_section_turns_the_arrows_with_the_page() {
        let text = layers(&sample(), &Options { axis: Some(Axis::X), ..Options::default() });
        // From the east, west is away and north is right.
        assert!(text.contains("x=1 (z 1..0 right, y 1..0 down)\n  1 0\n1 . Rd\n0 . #\n"), "{text}");
        assert!(text.contains("x=3 (z 1..0 right, y 1..1 down)\n  1 0\n1 O^.\n"), "{text}");
    }

    #[test]
    fn a_section_from_the_south_has_east_on_the_right() {
        let text = layers(&sample(), &Options { axis: Some(Axis::Z), ..Options::default() });
        assert!(text.contains("z=0 (x 0..3 right, y 1..0 down)\n  0 1 2 3\n1 + R<A<.\n0 # # # .\n"), "{text}");
        assert!(text.contains("z=1 (x 0..3 right, y 1..0 down)\n  0 1 2 3\n1 . . . O^\n0 . . . .\n"), "{text}");
        let v = volume(&[
            ((0, 0, 0), "observer[facing=south]"),
            ((1, 0, 0), "observer[facing=north]"),
            ((2, 0, 0), "observer[facing=east]"),
            ((3, 0, 0), "observer[facing=down]"),
        ]);
        let text = layers(&v, &Options { axis: Some(Axis::Z), ..Options::default() });
        assert!(text.contains("\n0 OuOdO>Ov\n"), "{text}");
        let v = volume(&[((0, 0, 0), "observer[facing=south]"), ((0, 0, 1), "observer[facing=north]")]);
        let text = layers(&v, &Options { axis: Some(Axis::X), ..Options::default() });
        assert!(text.contains("\n  1 0\n0 O>O<\n"), "{text}");
    }

    /// Not every block says `facing` for the way it is put.
    #[test]
    fn each_kind_of_block_has_its_arrow() {
        for (state, want) in [
            ("lever[face=floor,facing=north]", Some(Dir::Up)),
            ("lever[face=ceiling,facing=north]", Some(Dir::Down)),
            ("lever[face=wall,facing=north]", Some(Dir::North)),
            ("crafter[orientation=down_east]", Some(Dir::Down)),
            ("rail[shape=ascending_west]", Some(Dir::West)),
            ("rail[shape=north_south]", None),
            ("stone", None),
        ] {
            assert_eq!(arrow(&BlockState::parse(state).unwrap()), want, "{state}");
        }
    }

    #[test]
    fn only_what_changed_is_shown() {
        let only = HashSet::from([Pos::new(2, 1, 0), Pos::new(3, 1, 0)]);
        let text = layers(&sample(), &Options { only: Some(only), ..Options::default() });
        assert!(!text.contains("y=0"), "{text}");
        assert!(text.contains("\n0 : R<!\n1 . . :\n"), "{text}");
    }

    #[test]
    fn an_empty_layer_is_told_in_a_line() {
        let mut v = sample();
        (0..4).for_each(|x| v.set(Pos::new(x, 2, 0), v.get(Pos::new(x, 1, 0)).clone()));
        for p in Area::new(Pos::new(0, 1, 0), Pos::new(3, 1, 1)).iter() {
            v.set(p, BlockState::new("air"));
        }
        let text = layers(&v, &Options::default());
        assert!(text.contains("\ny=1: no blocks\ny=2 (x 0..2 right, z 0..0 down)\n"), "{text}");
    }

    #[test]
    fn alike_layers_are_shown_once() {
        let mut v = Volume::new(Area::new(Pos::ZERO, Pos::new(1, 9, 1)));
        for y in 0..10 {
            v.set(Pos::new(0, y, 0), BlockState::new("stone"));
        }
        let text = layers(&v, &Options::default());
        assert!(text.contains("y=0..9, all alike"), "{text}");
        assert_eq!(text.matches("y=").count(), 1);
    }

    #[test]
    fn many_kinds_all_get_their_own_symbol() {
        let mut v = Volume::new(Area::new(Pos::ZERO, Pos::new(199, 0, 0)));
        for i in 0..200 {
            v.set(Pos::new(i, 0, 0), BlockState::new(&format!("block_{i}")));
        }
        let legend = Legend::new(&v, false);
        let symbols: HashSet<&str> = legend.entries.iter().map(|e| e.0.as_str()).collect();
        assert_eq!(symbols.len(), 200);
    }
}

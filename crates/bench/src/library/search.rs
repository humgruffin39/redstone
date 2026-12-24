use super::words::{Term, plain, size, terms, things};
use super::{Entry, Input, Run};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Default)]
pub struct Query {
    pub text: String,
    /// Parts of the names of blocks it must have.
    pub blocks: Vec<String>,
    /// The largest size allowed, turned either way.
    pub size: Option<[i32; 3]>,
}

pub struct Found<'a> {
    pub hits: Vec<&'a Entry>,
    /// How many more match, including near duplicates and those from the same page.
    pub more: usize,
    /// Terms that none of the hits answers.
    pub missing: Vec<String>,
}

struct Texts {
    title: String,
    /// The folders and the file's name.
    path: String,
    category: String,
    about: String,
}

/// The lowest weighted share of the query that a design must match to be shown.
const LEAST: f64 = 0.45;

pub fn search<'a>(entries: &'a [Entry], q: &Query, offset: usize, limit: usize) -> Found<'a> {
    let asked = terms(&q.text);
    let fits: Vec<(&Entry, Texts)> = entries
        .iter()
        .filter(|e| e.broken.is_none() && is_machine(e) && has_blocks(e, &q.blocks) && is_within(e, q.size))
        .map(|e| {
            let name = e.path.rsplit_once('.').map_or(e.path.as_str(), |(p, _)| p);
            (
                e,
                Texts {
                    title: plain(&e.title),
                    path: plain(name),
                    category: plain(&e.category),
                    about: plain(&e.about),
                },
            )
        })
        .collect();
    // How well each design answers each term, and how rare such answers are.
    let marks: Vec<Vec<f64>> = fits.iter().map(|(e, t)| marks(e, t, &asked)).collect();
    let rare: Vec<f64> = (0..asked.len())
        .map(|i| {
            let n = marks.iter().filter(|m| m[i] >= 0.4).count();
            let rare = ((fits.len() as f64 + 1.0) / (n as f64 + 1.0)).ln().clamp(0.5, 5.0);
            // Many things are called a station; the other terms say more.
            if asked[i].name() == "station" && asked.len() > 1 { rare * 0.4 } else { rare }
        })
        .collect();
    let all: f64 = rare.iter().sum();
    let mut scored: Vec<(f64, &Entry)> = fits
        .iter()
        .zip(&marks)
        .filter_map(|((e, _), m)| {
            let part = if all > 0.0 { m.iter().zip(&rare).map(|(m, r)| m * r).sum::<f64>() / all } else { 1.0 };
            (part >= LEAST).then(|| (part.powi(3) * worth(e) * proof(e, &asked), *e))
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
    let (mut twins, mut pages) = (HashSet::new(), HashMap::new());
    let hits: Vec<&Entry> = scored
        .iter()
        .map(|(_, e)| *e)
        .filter(|e| {
            let new = twins.insert(twin(e));
            // Files in one repository have the same page, but not the same folder.
            let folder = e.path.rsplit_once('/').map_or("", |(f, _)| f);
            let from = pages.entry((e.page.as_str(), folder)).or_insert(0);
            *from += usize::from(new);
            new && (e.page.is_empty() || *from <= 2)
        })
        .collect();
    let shown: Vec<&Entry> = hits.iter().skip(offset).take(limit).copied().collect();
    let best = |i: usize| {
        fits.iter()
            .zip(&marks)
            .filter(|((e, _), _)| shown.iter().any(|s| s.id == e.id))
            .map(|(_, m)| m[i])
            .fold(0.0, f64::max)
    };
    let missing = (0..asked.len()).filter(|i| best(*i) < 0.4).map(|i| asked[i].name()).collect();
    Found { missing, more: scored.len().saturating_sub(offset + shown.len()), hits: shown }
}

/// Whether there is a machine in it; a house with a lamp does not count.
fn is_machine(e: &Entry) -> bool {
    let parts: usize = e.parts.iter().map(|(_, n)| n).sum();
    let plain = [
        "redstone_lamp",
        "furnace",
        "smoker",
        "blast_furnace",
        "composter",
        "cauldron",
        "bell",
        "lectern",
        "lightning_rod",
        "tnt",
        "jukebox",
    ];
    let working = e
        .parts
        .iter()
        .filter(|(k, _)| !plain.contains(&k.as_str()) && !k.ends_with("_button"))
        .map(|(_, n)| n)
        .sum::<usize>();
    working >= 2 && parts * 200 >= e.blocks
}

fn has_blocks(e: &Entry, wanted: &[String]) -> bool {
    wanted.iter().all(|w| {
        let w = w.trim().trim_start_matches("minecraft:").replace(' ', "_").to_lowercase();
        e.parts.iter().any(|(k, _)| k.contains(&w)) || e.entities.keys().any(|k| k.contains(&w))
    })
}

fn is_within(e: &Entry, most: Option<[i32; 3]>) -> bool {
    let Some([x, y, z]) = most else { return true };
    let [a, b, c] = e.size;
    b <= y && (a <= x && c <= z || a <= z && c <= x)
}

/// Designs with the same parts in the same space count as copies of each other.
fn twin(e: &Entry) -> String {
    let [a, b, c] = e.size;
    let mut parts = e.parts.clone();
    parts.sort();
    format!("{b} {} {} {parts:?}", a.min(c), a.max(c))
}

/// Matches whole words: `sticky_piston` has `piston`, but `slime_block` has no `lock`.
fn has_word(block: &str, words: &str) -> bool {
    format!("_{block}_").contains(&format!("_{words}_"))
}

/// From 0 to 1 for each term.
fn marks(e: &Entry, t: &Texts, asked: &[Term]) -> Vec<f64> {
    let [title, path, category, about] = [&t.title, &t.path, &t.category, &t.about].map(|t| things(t));
    let seen = seen(e);
    let texts = [(&t.title, 1.0), (&t.path, 0.8), (&t.about, 0.45)];
    asked
        .iter()
        .map(|term| match term {
            Term::Thing(k) => {
                let name = super::words::name(*k).replace(' ', "_");
                let part = || e.parts.iter().any(|(p, n)| has_word(p, &name) && *n * 12 >= e.blocks.min(120));
                let marks = [
                    (title.contains(k), 1.0),
                    (seen.contains(&super::words::name(*k)), 0.9),
                    (path.contains(k), 0.8),
                    (part(), 0.6),
                    (category.contains(k), 0.5),
                    (about.contains(k), 0.45),
                ];
                marks.iter().filter(|(is, _)| *is).map(|(_, m)| *m).fold(0.0, f64::max)
            }
            Term::Word(w) => {
                let word = format!(" {w} ");
                let text = texts.iter().filter(|(t, _)| t.contains(&word)).map(|(_, m)| *m).fold(0.0, f64::max);
                if e.parts.iter().any(|(p, _)| has_word(p, w)) { text.max(0.6) } else { text }
            }
            Term::Size(a, b) => {
                let same = |x: u32, y: u32| (x, y) == (*a, *b) || (y, x) == (*a, *b);
                let measured = openings(e).any(|(w, h)| same(w, h));
                let said = |t: &str| t.split_whitespace().filter_map(size).any(|(x, y)| same(x, y));
                match (measured, said(&t.title) || said(&t.path), said(&t.about)) {
                    (true, _, _) => 1.0,
                    (_, true, _) => 0.9,
                    (_, _, true) => 0.5,
                    _ => 0.0,
                }
            }
        })
        .collect()
}

fn inputs(e: &Entry) -> impl Iterator<Item = &Input> {
    e.run.iter().flat_map(|r| &r.inputs)
}

fn openings(e: &Entry) -> impl Iterator<Item = (u32, u32)> + '_ {
    inputs(e).filter_map(|i| i.opens.as_ref()).map(|o| (o.width, o.height))
}

/// The things a design was seen to be, by their names in `THINGS`.
fn seen(e: &Entry) -> Vec<&'static str> {
    let mut out = Vec::new();
    let Some(r) = &e.run else { return out };
    if openings(e).next().is_some() {
        out.push("door");
    }
    if r.period.is_some() && e.blocks <= 60 {
        out.push("clock");
    }
    if inputs(e).any(|i| i.travels && i.goes_on) {
        out.push("flying machine");
    }
    out
}

pub fn works(r: &Run) -> bool {
    let input = |i: &Input| i.opens.is_some() || !i.moves.is_empty() || i.items > 0 || i.travels;
    r.period.is_some() || !r.rests || r.fed.is_some() || r.grown.is_some() || r.inputs.iter().any(input)
}

/// How far a design can be relied on and learnt from.
fn worth(e: &Entry) -> f64 {
    let mut out = match &e.run {
        None => 0.45,
        Some(r) => {
            let lost: usize = r.lost.iter().chain(r.inputs.iter().flat_map(|i| &i.lost)).map(|(_, n)| n).sum();
            let mut w = if works(r) { 1.0 } else { 0.75 };
            // A few parts may break off by design; many mean a bad copy or another game version.
            w *= if lost > 8 {
                0.5
            } else if lost > 0 {
                0.8
            } else {
                1.0
            };
            w * if r.uncertain.is_empty() { 1.0 } else { 0.9 }
        }
    };
    if e.game.as_deref() == Some("agrees") {
        out *= 1.1;
    }
    // A small design is quicker to read.
    out *= match e.blocks {
        0..=400 => 1.0,
        401..=1500 => 0.93,
        1501..=6000 => 0.82,
        6001..=20_000 => 0.65,
        _ => 0.45,
    };
    let parts: usize = e.parts.iter().map(|(_, n)| n).sum();
    if parts * 20 < e.blocks { out * 0.7 } else { out }
}

/// Whether it was seen to do what is asked for, where running shows that.
fn proof(e: &Entry, asked: &[Term]) -> f64 {
    let asks = |n: &str| asked.iter().any(|t| matches!(t, Term::Thing(k) if super::words::name(*k) == n));
    let Some(r) = &e.run else { return 1.0 };
    let mut out = 1.0;
    if ["door", "trapdoor", "entrance"].iter().any(|n| asks(n)) {
        let leaf = |i: &Input| i.moves.iter().any(|(k, _)| k.ends_with("door") || k.ends_with("_gate"));
        out *= if openings(e).next().is_some() {
            1.25
        } else if inputs(e).any(leaf) {
            1.1
        } else {
            0.7
        };
    }
    if asks("clock") {
        out *= if r.period.is_some() || inputs(e).any(|i| i.period.is_some()) { 1.25 } else { 0.9 };
    }
    if asks("sorter") || asks("filter") {
        out *= match &r.fed {
            Some(f) if f.parted.is_some() => 1.5,
            Some(_) => 1.0,
            None => 0.85,
        };
    }
    if asks("unloader") || asks("loader") || asks("item elevator") {
        out *= if r.fed.is_some() || inputs(e).any(|i| i.items > 0) { 1.2 } else { 0.9 };
    }
    if asks("farm") && r.grown.is_some() {
        out *= 1.25;
    }
    out
}

pub fn behaviour(e: &Entry, most: usize) -> Vec<String> {
    let Some(r) = &e.run else {
        return vec![format!("not run: {}", e.not_run.as_deref().unwrap_or("unknown why"))];
    };
    let mut out = Vec::new();
    let mut inputs: Vec<&Input> = r.inputs.iter().collect();
    // What opens a passage comes first, then what does the most.
    inputs.sort_by_key(|i| {
        std::cmp::Reverse((
            i.opens.as_ref().map_or(0, |o| o.cells()),
            i.items,
            i.moves.iter().map(|(_, n)| n).sum::<usize>(),
        ))
    });
    out.extend(inputs.iter().take(most).map(|i| told(i)));
    if r.all_inputs > most.min(inputs.len()) {
        out.push(format!("{} inputs in all", r.all_inputs));
    }
    if let Some(f) = &r.fed {
        let from = f.from.map_or(String::new(), |p| format!(" put into {}", xyz(p)));
        let but = f.parted.as_ref().map_or(String::new(), |o| format!(", {o} put in with them elsewhere"));
        out.push(format!("{} of 16 {}{from} come to {}{but}", f.count.min(16), f.item, xyz(f.to)));
    }
    if let Some(f) = &r.grown {
        out.push(format!("with growth sped up it gathers {} (seen at {})", f.item, xyz(f.to)));
    }
    match r.period {
        Some(p) => out.push(format!("runs by itself, repeating every {p} ticks")),
        None if !r.rests => out.push("runs by itself".into()),
        None => {}
    }
    if out.is_empty() {
        out.push("has no lever, button or plate, and does nothing by itself".into());
    }
    let lost: Vec<String> = r.lost.iter().map(|(k, n)| format!("{n} {k}")).collect();
    if !lost.is_empty() {
        out.push(format!("LOSES {} once it runs", lost.join(", ")));
    }
    if !r.uncertain.is_empty() {
        out.push(format!("not copied by the simulator: {}", r.uncertain[..r.uncertain.len().min(2)].join("; ")));
    }
    out
}

/// A position in the form the tools accept.
fn xyz(p: rdk_core::Pos) -> String {
    format!("[{},{},{}]", p.x, p.y, p.z)
}

fn told(i: &Input) -> String {
    let mut does = Vec::new();
    if let Some(o) = &i.opens {
        let place = if o.axis == rdk_core::Axis::Y { " in the floor" } else { "" };
        let (does_so, back) = if o.shuts { ("shuts", "opens again") } else { ("opens", "shuts again") };
        let back = match (o.back, i.toggles) {
            (true, _) => format!(", {back} by itself or when let go"),
            (_, true) => format!(", {back} at a second press"),
            _ => ", stays so".to_string(),
        };
        does.push(format!("{does_so} a {}x{} way{place} at {}{back}", o.width, o.height, xyz(o.at)));
    }
    if !i.moves.is_empty() {
        let moves: Vec<String> = i.moves.iter().take(3).map(|(k, n)| format!("{n} {k}")).collect();
        does.push(format!("works {}", moves.join(", ")));
    }
    if i.items > 0 {
        does.push(format!("moves {} items", i.items));
    }
    if i.travels {
        does.push("sends blocks far off".into());
    }
    if does.is_empty() {
        does.push("does nothing seen".into());
    }
    let time = match (i.goes_on, i.period) {
        (_, Some(p)) => format!("goes on every {p} ticks"),
        (true, None) => "goes on".into(),
        _ => format!("{} ticks", i.ticks),
    };
    let lost: usize = i.lost.iter().map(|(_, n)| n).sum();
    let lost = if lost > 0 { format!(", LOSES {lost} parts") } else { String::new() };
    let block = if i.block == "power" { "a redstone block put at" } else { &i.block };
    format!(
        "{block} {}: {} ({time}{}{lost})",
        xyz(i.at),
        does.join("; "),
        if i.returns {
            ""
        } else if i.toggles {
            ", a second press undoes it"
        } else {
            ", ends up otherwise"
        }
    )
}

#[cfg(test)]
mod tests {
    use super::super::Opening;
    use super::*;
    use rdk_core::{Axis, Pos};

    fn design(id: &str, title: &str, opens: Option<(u32, u32)>) -> Entry {
        let opens = opens.map(|(width, height)| Opening {
            at: Pos::ZERO,
            width,
            height,
            axis: Axis::X,
            shuts: false,
            back: true,
        });
        let input = Input {
            block: "lever".into(),
            opens,
            moves: vec![("sticky_piston".into(), 4)],
            returns: true,
            ..Input::default()
        };
        Entry {
            id: id.into(),
            path: format!("{id}.schem"),
            title: title.into(),
            size: [5, 5, id.len() as i32],
            blocks: 50,
            parts: vec![("sticky_piston".into(), id.len() + 3), ("lever".into(), 1)],
            run: Some(Run { rests: true, inputs: vec![input], all_inputs: 1, ..Run::default() }),
            ..Entry::default()
        }
    }

    fn ids(all: &[Entry], text: &str) -> Vec<String> {
        let q = Query { text: text.into(), ..Query::default() };
        search(all, &q, 0, 10).hits.iter().map(|e| e.id.clone()).collect()
    }

    #[test]
    fn what_was_seen_comes_before_what_is_only_said() {
        let mut broken = design("a", "2x2 piston door", Some((2, 2)));
        broken.broken = Some("damaged".into());
        let mut house = design("bb", "House with a 2x2 door", None);
        (house.blocks, house.run) = (9000, None);
        let said = design("ccc", "2x2 piston door", None);
        let seen = design("dddd", "Sesame", Some((2, 2)));
        let right = design("eeeee", "Piston Door 2×2", Some((2, 2)));
        let wide = design("ffffff", "piston door", Some((3, 3)));
        let mut copy = right.clone();
        copy.id = "z".into();
        let all = [broken, house, said, seen, right, wide, copy];
        assert_eq!(ids(&all, "2x2 piston door")[..3], ["eeeee", "dddd", "ccc"]);
        assert!(!ids(&all, "2x2 piston door").iter().any(|i| ["a", "bb", "z"].contains(&i.as_str())));
        assert_eq!(ids(&all, "ピストンの扉 3x3")[0], "ffffff");
        assert!(has_word("bubble_column", "bubble_column") && !has_word("slime_block", "lock"));
        assert!(ids(&all, "brewer").is_empty());
    }

    #[test]
    fn blocks_and_size_narrow_it() {
        let all = [design("a", "door", None), design("bb", "door", None)];
        let q = |blocks: &[&str], size| Query {
            text: "door".into(),
            blocks: blocks.iter().map(|b| b.to_string()).collect(),
            size,
        };
        assert_eq!(search(&all, &q(&["sticky_piston"], None), 0, 9).hits.len(), 2);
        assert_eq!(search(&all, &q(&["observer"], None), 0, 9).hits.len(), 0);
        // Turned, 5 x 5 x 1 fits as well.
        assert_eq!(search(&all, &q(&[], Some([1, 5, 5])), 0, 9).hits.len(), 1);
        let found = search(&all, &q(&[], None), 1, 1);
        assert_eq!((found.hits.len(), found.more), (1, 0));
    }
}

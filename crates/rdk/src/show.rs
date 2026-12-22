//! Worlds and changes as short text.

use rdk_core::data::{GameData, StateId};
use rdk_core::nbt::{Nbt, to_snbt};
use rdk_core::{Area, Axis, Pos, Volume};
use rdk_schematic::view;
use rdk_sim::Change;
use std::collections::{BTreeSet, HashMap};

pub fn area(a: Area) -> String {
    format!("[[{},{},{}],[{},{},{}]]", a.min.x, a.min.y, a.min.z, a.max.x, a.max.y, a.max.z)
}

/// A state with the properties that are not the block's default.
pub fn state(data: &GameData, id: StateId) -> String {
    let (now, block) = (data.to_state(id), data.block_of(id));
    let usual = data.to_state(block.default_state);
    let own: Vec<String> =
        now.props.iter().filter(|(k, v)| usual.get(k) != Some(v)).map(|(k, v)| format!("{k}={v}")).collect();
    if own.is_empty() { now.short_name().to_string() } else { format!("{}[{}]", now.short_name(), own.join(",")) }
}

/// What a change did: the properties that changed, or both blocks.
pub fn delta(data: &GameData, from: StateId, to: StateId) -> String {
    let (a, b) = (data.to_state(from), data.to_state(to));
    if a.name != b.name {
        return format!("{} -> {}", state(data, from), state(data, to));
    }
    let props: Vec<String> = b
        .props
        .iter()
        .filter_map(|(k, v)| a.get(k).filter(|old| old != v).map(|old| format!("{k}={old}->{v}")))
        .collect();
    format!("{} {}", b.short_name(), props.join(" "))
}

pub fn change(data: &GameData, number: usize, c: &Change) -> String {
    format!("#{number} t{} {} {}: {}", c.tick, c.phase.name(), c.pos, delta(data, c.from, c.to))
}

/// Text cut to `most` characters.
pub fn cut(s: &str, most: usize) -> String {
    match s.char_indices().nth(most) {
        Some((i, _)) => format!("{}... ({} characters)", &s[..i], s.chars().count()),
        None => s.to_string(),
    }
}

/// A tag without the keys that say what is shown already.
pub fn tag(v: &Nbt, without: &[&str], most: usize) -> Option<String> {
    let Nbt::Compound(m) = v else { return None };
    let rest: HashMap<String, Nbt> =
        m.iter().filter(|(k, _)| !without.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
    (!rest.is_empty()).then(|| cut(&to_snbt(&Nbt::Compound(rest)), most))
}

/// The slices of a build along `axis` as [`view::layers`] draws them, as many as fit into `cells`
/// blocks. Returns the drawing and the first slice left out.
pub fn layers(v: &Volume, axis: Axis, passing: bool, cells: usize) -> (String, Option<i32>) {
    let opts = view::Options { axis: Some(axis), passing, only: None };
    let Some(b) = v.bounds() else { return ("no blocks there".into(), None) };
    let along = |p: Pos| [p.x, p.y, p.z][axis as usize];
    let page = b.volume() / (along(b.max) - along(b.min) + 1) as usize;
    let used: BTreeSet<i32> = v.solid().map(|(p, _)| along(p)).collect();
    let next = used.iter().nth((cells / page).max(1)).copied();
    let text = match next {
        None => view::layers(v, &opts),
        Some(end) => {
            let mut part = b;
            match axis {
                Axis::X => part.max.x = end - 1,
                Axis::Y => part.max.y = end - 1,
                Axis::Z => part.max.z = end - 1,
            }
            view::layers(&v.crop(part), &opts)
        }
    };
    (text.trim_end().to_string(), next)
}

/// How to ask for the slices from `next` on.
pub fn go_on(a: Area, axis: Axis, next: i32) -> String {
    let mut a = a;
    match axis {
        Axis::X => a.min.x = next,
        Axis::Y => a.min.y = next,
        Axis::Z => a.min.z = next,
    }
    format!("there is more: go on with \"layers\": {}", area(a))
}

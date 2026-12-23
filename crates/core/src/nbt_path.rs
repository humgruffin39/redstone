//! Paths into NBT, as `NbtPathArgument` reads and applies them: `foo.bar[0]`, `[]`,
//! `[{id:"a"}]`, `foo{a:1b}` and a leading `{a:1b}`.

use crate::nbt::{Nbt, byte_value, int_value, long_value, snbt_prefix, subset};

/// Why a path could not be read or applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathError {
    /// `ERROR_INVALID_NODE` or bad NBT in a pattern.
    Invalid,
    /// `ERROR_NOTHING_FOUND`.
    NotFound,
    /// `ERROR_DATA_TOO_DEEP`.
    TooDeep,
    /// `ERROR_EXPECTED_LIST`.
    ExpectedList,
    /// `ERROR_INVALID_INDEX`.
    InvalidIndex,
}

#[derive(Clone, Debug, PartialEq)]
enum Node {
    All,
    Child(String),
    Index(i32),
    MatchElement(Nbt),
    MatchObject(String, Nbt),
    MatchRoot(Nbt),
}

/// `NbtPathArgument.NbtPath`.
#[derive(Clone, Debug, PartialEq)]
pub struct NbtPath {
    text: String,
    nodes: Vec<Node>,
}

/// One step from a tag to a tag it holds.
#[derive(Clone, Debug)]
enum Step {
    Key(String),
    At(usize),
}

/// Where a tag is under the root.
type Place = Vec<Step>;

/// `CollectionTag.size`, for lists and arrays.
pub fn collection_len(v: &Nbt) -> Option<usize> {
    match v {
        Nbt::List(l) => Some(l.len()),
        Nbt::ByteArray(a) => Some(a.len()),
        Nbt::IntArray(a) => Some(a.len()),
        Nbt::LongArray(a) => Some(a.len()),
        _ => None,
    }
}

/// `CollectionTag.get`.
pub fn collection_get(v: &Nbt, i: usize) -> Option<Nbt> {
    match v {
        Nbt::List(l) => l.get(i).cloned(),
        Nbt::ByteArray(a) => a.get(i).map(|n| Nbt::Byte(*n)),
        Nbt::IntArray(a) => a.get(i).map(|n| Nbt::Int(*n)),
        Nbt::LongArray(a) => a.get(i).map(|n| Nbt::Long(*n)),
        _ => None,
    }
}

/// The number an array tag takes from `v`: its `byteValue`, `intValue` or `longValue`.
fn element_of(array: &Nbt, v: &Nbt) -> Option<i64> {
    match array {
        Nbt::ByteArray(_) => byte_value(v).map(i64::from),
        Nbt::IntArray(_) => int_value(v).map(i64::from),
        _ => long_value(v),
    }
}

/// An array tag as a list of numbers, changed by `f` and written back.
fn on_array(v: &mut Nbt, f: impl FnOnce(&mut Vec<i64>)) {
    let mut n: Vec<i64> = match v {
        Nbt::ByteArray(a) => a.iter().map(|x| *x as i64).collect(),
        Nbt::IntArray(a) => a.iter().map(|x| *x as i64).collect(),
        Nbt::LongArray(a) => a.iter().copied().collect(),
        _ => return,
    };
    f(&mut n);
    *v = match v {
        Nbt::ByteArray(_) => Nbt::ByteArray(fastnbt::ByteArray::new(n.into_iter().map(|x| x as i8).collect())),
        Nbt::IntArray(_) => Nbt::IntArray(fastnbt::IntArray::new(n.into_iter().map(|x| x as i32).collect())),
        _ => Nbt::LongArray(fastnbt::LongArray::new(n)),
    };
}

/// `CollectionTag.addTag(index, tag)`: false when an array cannot hold the tag.
/// `Err` is the game's `IndexOutOfBoundsException`.
fn collection_add(v: &mut Nbt, i: usize, tag: Nbt) -> Result<bool, PathError> {
    let len = collection_len(v).unwrap_or(0);
    match v {
        Nbt::List(_) | Nbt::ByteArray(_) | Nbt::IntArray(_) | Nbt::LongArray(_) if i > len => {
            // An array checks the tag's kind before it reaches the index.
            if !matches!(v, Nbt::List(_)) && element_of(v, &tag).is_none() {
                return Ok(false);
            }
            Err(PathError::InvalidIndex)
        }
        Nbt::List(l) => {
            l.insert(i, tag);
            Ok(true)
        }
        _ => {
            let Some(n) = element_of(v, &tag) else { return Ok(false) };
            on_array(v, |a| a.insert(i, n));
            Ok(true)
        }
    }
}

/// `CollectionTag.setTag(index, tag)`.
fn collection_set(v: &mut Nbt, i: usize, tag: Nbt) -> bool {
    match v {
        Nbt::List(l) => {
            l[i] = tag;
            true
        }
        _ => {
            let Some(n) = element_of(v, &tag) else { return false };
            on_array(v, |a| a[i] = n);
            true
        }
    }
}

fn collection_remove(v: &mut Nbt, i: usize) {
    match v {
        Nbt::List(l) => _ = l.remove(i),
        _ => on_array(v, |a| _ = a.remove(i)),
    }
}

fn collection_clear(v: &mut Nbt) {
    match v {
        Nbt::List(l) => l.clear(),
        _ => on_array(v, |a| a.clear()),
    }
}

/// `CompoundTag.merge`.
pub fn merge(into: &mut std::collections::HashMap<String, Nbt>, other: &std::collections::HashMap<String, Nbt>) {
    for (k, v) in other {
        match (into.get_mut(k), v) {
            (Some(Nbt::Compound(a)), Nbt::Compound(b)) => merge(a, b),
            _ => _ = into.insert(k.clone(), v.clone()),
        }
    }
}

/// `NbtPath.isTooDeep`.
fn too_deep(v: &Nbt, depth: usize) -> bool {
    depth >= 512
        || match v {
            Nbt::Compound(m) => m.values().any(|c| too_deep(c, depth + 1)),
            Nbt::List(l) => l.iter().any(|c| too_deep(c, depth + 1)),
            _ => false,
        }
}

impl Node {
    /// `createPreferredParentTag`: what a node before this one makes to hold it.
    fn parent(&self) -> Nbt {
        match self {
            Node::All | Node::Index(_) | Node::MatchElement(_) => Nbt::List(Vec::new()),
            _ => Nbt::Compound(Default::default()),
        }
    }

    /// The index `i` names in a collection of `len`, counting from the end when negative.
    fn index(i: i32, len: usize) -> Option<usize> {
        let at = if i < 0 { len as i64 + i as i64 } else { i as i64 };
        (0..len as i64).contains(&at).then_some(at as usize)
    }

    /// `getTag`: the steps to each tag the node picks out of `v`.
    fn pick(&self, v: &Nbt) -> Vec<Vec<Step>> {
        match self {
            Node::All => (0..collection_len(v).unwrap_or(0)).map(|i| vec![Step::At(i)]).collect(),
            Node::Child(k) => match v {
                Nbt::Compound(m) if m.contains_key(k) => vec![vec![Step::Key(k.clone())]],
                _ => Vec::new(),
            },
            Node::Index(i) => {
                collection_len(v).and_then(|n| Node::index(*i, n)).map(|i| vec![Step::At(i)]).into_iter().collect()
            }
            Node::MatchElement(p) => match v {
                Nbt::List(l) => {
                    l.iter().enumerate().filter(|(_, x)| subset(p, x)).map(|(i, _)| vec![Step::At(i)]).collect()
                }
                _ => Vec::new(),
            },
            Node::MatchObject(k, p) => match v {
                Nbt::Compound(m) if m.get(k).is_some_and(|x| subset(p, x)) => vec![vec![Step::Key(k.clone())]],
                _ => Vec::new(),
            },
            Node::MatchRoot(p) => match v {
                Nbt::Compound(_) if subset(p, v) => vec![Vec::new()],
                _ => Vec::new(),
            },
        }
    }

    /// `getOrCreateTag`: as `pick`, adding `child` (or the node's own pattern) where nothing is.
    fn pick_or_create(&self, v: &mut Nbt, child: &Nbt) -> Vec<Vec<Step>> {
        match self {
            Node::All if collection_len(v) == Some(0) => match collection_add(v, 0, child.clone()) {
                Ok(true) => vec![vec![Step::At(0)]],
                _ => Vec::new(),
            },
            Node::Child(k) => match v {
                Nbt::Compound(m) => {
                    m.entry(k.clone()).or_insert_with(|| child.clone());
                    vec![vec![Step::Key(k.clone())]]
                }
                _ => Vec::new(),
            },
            Node::MatchElement(p) => {
                let found = self.pick(v);
                match v {
                    Nbt::List(l) if found.is_empty() => {
                        l.push(p.clone());
                        vec![vec![Step::At(l.len() - 1)]]
                    }
                    _ => found,
                }
            }
            Node::MatchObject(k, p) => match v {
                Nbt::Compound(m) if !m.contains_key(k) => {
                    m.insert(k.clone(), p.clone());
                    vec![vec![Step::Key(k.clone())]]
                }
                _ => self.pick(v),
            },
            _ => self.pick(v),
        }
    }

    /// `setTag`: how many tags changed.
    fn set(&self, v: &mut Nbt, tag: &Nbt) -> i32 {
        match self {
            Node::All => {
                let Some(size) = collection_len(v) else { return 0 };
                if size == 0 {
                    _ = collection_add(v, 0, tag.clone());
                    return 1;
                }
                let same = (0..size).filter(|&i| collection_get(v, i).as_ref() == Some(tag)).count();
                if same == size {
                    return 0;
                }
                collection_clear(v);
                if collection_add(v, 0, tag.clone()) != Ok(true) {
                    return 0;
                }
                for i in 1..size {
                    _ = collection_add(v, i, tag.clone());
                }
                (size - same) as i32
            }
            Node::Child(k) => match v {
                Nbt::Compound(m) => (m.insert(k.clone(), tag.clone()).as_ref() != Some(tag)) as i32,
                _ => 0,
            },
            Node::Index(i) => match collection_len(v).and_then(|n| Node::index(*i, n)) {
                Some(at) => (collection_get(v, at).as_ref() != Some(tag) && collection_set(v, at, tag.clone())) as i32,
                None => 0,
            },
            Node::MatchElement(p) => match v {
                Nbt::List(l) if l.is_empty() => {
                    l.push(tag.clone());
                    1
                }
                Nbt::List(l) => {
                    let mut n = 0;
                    for x in l.iter_mut().filter(|x| subset(p, x)) {
                        if x != tag {
                            *x = tag.clone();
                            n += 1;
                        }
                    }
                    n
                }
                _ => 0,
            },
            Node::MatchObject(k, p) => match v {
                Nbt::Compound(m) => match m.get_mut(k) {
                    Some(x) if subset(p, x) && x != tag => {
                        *x = tag.clone();
                        1
                    }
                    _ => 0,
                },
                _ => 0,
            },
            Node::MatchRoot(_) => 0,
        }
    }

    /// `removeTag`: how many tags went.
    fn remove(&self, v: &mut Nbt) -> i32 {
        match self {
            Node::All => {
                let n = collection_len(v).unwrap_or(0);
                if n > 0 {
                    collection_clear(v);
                }
                n as i32
            }
            Node::Child(k) => match v {
                Nbt::Compound(m) => m.remove(k).is_some() as i32,
                _ => 0,
            },
            Node::Index(i) => match collection_len(v).and_then(|n| Node::index(*i, n)) {
                Some(at) => {
                    collection_remove(v, at);
                    1
                }
                None => 0,
            },
            Node::MatchElement(p) => match v {
                Nbt::List(l) => {
                    let n = l.len();
                    l.retain(|x| !subset(p, x));
                    (n - l.len()) as i32
                }
                _ => 0,
            },
            Node::MatchObject(k, p) => match v {
                Nbt::Compound(m) if m.get(k).is_some_and(|x| subset(p, x)) => m.remove(k).is_some() as i32,
                _ => 0,
            },
            Node::MatchRoot(_) => 0,
        }
    }
}

/// The tag at `place`; array elements have no tag of their own to change.
fn at_mut<'a>(root: &'a mut Nbt, place: &[Step]) -> Option<&'a mut Nbt> {
    place.iter().try_fold(root, |v, s| match (v, s) {
        (Nbt::Compound(m), Step::Key(k)) => m.get_mut(k),
        (Nbt::List(l), Step::At(i)) => l.get_mut(*i),
        _ => None,
    })
}

fn at(root: &Nbt, place: &[Step]) -> Option<Nbt> {
    let mut v = root.clone();
    for s in place {
        v = match (&v, s) {
            (Nbt::Compound(m), Step::Key(k)) => m.get(k)?.clone(),
            (c, Step::At(i)) => collection_get(c, *i)?,
            _ => return None,
        };
    }
    Some(v)
}

impl NbtPath {
    /// The keys of the root the path needs: the one it starts with, or those its pattern asks
    /// for. `None` when it takes the whole root.
    pub fn root_keys(&self) -> Option<Vec<&str>> {
        match self.nodes.first()? {
            Node::Child(k) | Node::MatchObject(k, _) => Some(vec![k]),
            Node::MatchRoot(Nbt::Compound(want)) if self.nodes.len() == 1 && want.is_empty() => None,
            Node::MatchRoot(Nbt::Compound(want)) => {
                let next = match self.nodes.get(1) {
                    Some(Node::Child(k) | Node::MatchObject(k, _)) => Some(k),
                    _ => None,
                };
                Some(want.keys().chain(next).map(String::as_str).collect())
            }
            _ => Some(Vec::new()),
        }
    }

    /// `NbtPathArgument.parse` of a whole string.
    pub fn parse(text: &str) -> Result<NbtPath, PathError> {
        let (path, used) = NbtPath::parse_prefix(text)?;
        if used == text.len() { Ok(path) } else { Err(PathError::Invalid) }
    }

    /// `NbtPathArgument.parse`: a path up to a space or the end, and how many bytes it took.
    pub fn parse_prefix(text: &str) -> Result<(NbtPath, usize), PathError> {
        let b = text.as_bytes();
        let mut i = 0;
        let mut nodes = Vec::new();
        let pattern = |i: &mut usize| -> Result<Nbt, PathError> {
            let (v, used) = snbt_prefix(&text[*i..]).map_err(|_| PathError::Invalid)?;
            *i += used;
            Ok(v)
        };
        while i < b.len() && b[i] != b' ' {
            let node = match b[i] {
                b'[' => {
                    i += 1;
                    match b.get(i) {
                        Some(b'{') => {
                            let p = pattern(&mut i)?;
                            if b.get(i) != Some(&b']') {
                                return Err(PathError::Invalid);
                            }
                            i += 1;
                            Node::MatchElement(p)
                        }
                        Some(b']') => {
                            i += 1;
                            Node::All
                        }
                        _ => {
                            let end = text[i..].find(']').ok_or(PathError::Invalid)? + i;
                            let n = text[i..end].parse().map_err(|_| PathError::Invalid)?;
                            i = end + 1;
                            Node::Index(n)
                        }
                    }
                }
                b'{' if nodes.is_empty() => Node::MatchRoot(pattern(&mut i)?),
                b'{' => return Err(PathError::Invalid),
                q => {
                    let name = if q == b'"' || q == b'\'' {
                        match pattern(&mut i)? {
                            Nbt::String(s) => s,
                            _ => return Err(PathError::Invalid),
                        }
                    } else {
                        let start = i;
                        while i < b.len() && !b" \"'[].{}".contains(&b[i]) {
                            i += 1;
                        }
                        text[start..i].to_string()
                    };
                    if name.is_empty() {
                        return Err(PathError::Invalid);
                    }
                    if b.get(i) == Some(&b'{') { Node::MatchObject(name, pattern(&mut i)?) } else { Node::Child(name) }
                }
            };
            nodes.push(node);
            if i < b.len() && !b" [{".contains(&b[i]) {
                if b[i] != b'.' {
                    return Err(PathError::Invalid);
                }
                i += 1;
            }
        }
        if nodes.is_empty() {
            return Err(PathError::Invalid);
        }
        Ok((NbtPath { text: text[..i].to_string(), nodes }, i))
    }

    /// `asString`.
    pub fn text(&self) -> &str {
        &self.text
    }

    fn places(root: &Nbt, nodes: &[Node]) -> Vec<Place> {
        let mut found: Vec<Place> = vec![Vec::new()];
        for n in nodes {
            let mut next = Vec::new();
            for p in &found {
                let Some(v) = at(root, p) else { continue };
                next.extend(n.pick(&v).into_iter().map(|s| [p.clone(), s].concat()));
            }
            found = next;
        }
        found
    }

    /// `get`: the tags the path names; at least one.
    pub fn get(&self, root: &Nbt) -> Result<Vec<Nbt>, PathError> {
        let found: Vec<Nbt> = NbtPath::places(root, &self.nodes).iter().filter_map(|p| at(root, p)).collect();
        if found.is_empty() { Err(PathError::NotFound) } else { Ok(found) }
    }

    /// `countMatching`.
    pub fn count(&self, root: &Nbt) -> usize {
        NbtPath::places(root, &self.nodes).len()
    }

    fn create(root: &mut Nbt, nodes: &[Node], child: &[Nbt]) -> Result<Vec<Place>, PathError> {
        let mut found: Vec<Place> = vec![Vec::new()];
        for (n, c) in nodes.iter().zip(child) {
            let mut next = Vec::new();
            for p in &found {
                // An array's elements hold nothing.
                let Some(v) = at_mut(root, p) else { continue };
                next.extend(n.pick_or_create(v, c).into_iter().map(|s| [p.clone(), s].concat()));
            }
            if next.is_empty() {
                return Err(PathError::NotFound);
            }
            found = next;
        }
        Ok(found)
    }

    /// `getOrCreateParents`.
    fn parents(&self, root: &mut Nbt) -> Result<Vec<Place>, PathError> {
        let child: Vec<Nbt> = self.nodes[1..].iter().map(Node::parent).collect();
        NbtPath::create(root, &self.nodes[..self.nodes.len() - 1], &child)
    }

    /// `getOrCreate`, with `f` run on each tag.
    pub fn for_each_or_create(&self, root: &mut Nbt, new: &Nbt, mut f: impl FnMut(&mut Nbt)) -> Result<(), PathError> {
        let last = &self.nodes[self.nodes.len() - 1];
        for p in self.parents(root)? {
            let Some(v) = at_mut(root, &p) else { continue };
            for s in last.pick_or_create(v, new) {
                if let Some(t) = at_mut(v, &s) {
                    f(t);
                }
            }
        }
        Ok(())
    }

    /// `set`: how many tags changed.
    pub fn set(&self, root: &mut Nbt, tag: &Nbt) -> Result<i32, PathError> {
        if too_deep(tag, self.nodes.len()) {
            return Err(PathError::TooDeep);
        }
        let last = &self.nodes[self.nodes.len() - 1];
        let places = self.parents(root)?;
        Ok(places.iter().map(|p| at_mut(root, p).map_or(0, |v| last.set(v, tag))).sum())
    }

    /// `insert`: how many lists changed.
    pub fn insert(&self, index: i32, root: &mut Nbt, tags: &[Nbt]) -> Result<i32, PathError> {
        if tags.iter().any(|t| too_deep(t, self.nodes.len())) {
            return Err(PathError::TooDeep);
        }
        let mut changed = 0;
        let mut failed = None;
        self.for_each_or_create(root, &Nbt::List(Vec::new()), |v| {
            if failed.is_some() {
                return;
            }
            let Some(size) = collection_len(v) else {
                failed = Some(PathError::ExpectedList);
                return;
            };
            let mut at = if index < 0 { size as i64 + index as i64 + 1 } else { index as i64 };
            let mut modified = false;
            for t in tags {
                match usize::try_from(at).map_err(|_| PathError::InvalidIndex).and_then(|i| collection_add(v, i, t.clone())) {
                    Ok(true) => {
                        at += 1;
                        modified = true;
                    }
                    Ok(false) => {}
                    Err(e) => {
                        failed = Some(e);
                        return;
                    }
                }
            }
            changed += modified as i32;
        })?;
        failed.map_or(Ok(changed), Err)
    }

    /// `remove`: how many tags went.
    pub fn remove(&self, root: &mut Nbt) -> i32 {
        let last = self.nodes.len() - 1;
        let places = NbtPath::places(root, &self.nodes[..last]);
        // From the last on, so that the places before stay where they are.
        places.iter().rev().map(|p| at_mut(root, p).map_or(0, |v| self.nodes[last].remove(v))).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nbt::from_snbt;

    fn tag(s: &str) -> Nbt {
        from_snbt(s).unwrap()
    }

    fn path(s: &str) -> NbtPath {
        NbtPath::parse(s).unwrap()
    }

    #[test]
    fn paths_pick_children_indices_and_matches() {
        let v = tag(r#"{a:{"b c":[1,2,3]},l:[{id:"x",n:1},{id:"y",n:2}],i:[I;4,5]}"#);
        let get = |p: &str| path(p).get(&v);
        assert_eq!(get("a.\"b c\"[1]"), Ok(vec![Nbt::Int(2)]));
        assert_eq!(get("a.\"b c\"[-1]"), Ok(vec![Nbt::Int(3)]));
        assert_eq!(get("a.\"b c\"[]"), Ok(vec![Nbt::Int(1), Nbt::Int(2), Nbt::Int(3)]));
        assert_eq!(get("l[{id:\"y\"}].n"), Ok(vec![Nbt::Int(2)]));
        assert_eq!(get("i[0]"), Ok(vec![Nbt::Int(4)]));
        assert_eq!(get("{i:[I;4,5]}.i[1]"), Ok(vec![Nbt::Int(5)]));
        assert_eq!(get("a{x:1}"), Err(PathError::NotFound));
        assert_eq!(get("l[5]"), Err(PathError::NotFound));
        for bad in ["", "a..b", "a.", "[x]", "a.{b:1}"] {
            // A trailing dot reads as an end, as `parse` stops when nothing is left.
            assert_eq!(NbtPath::parse(bad).is_ok(), bad == "a.", "{bad}");
        }
    }

    /// `ByteArrayTag.addTag` and `setTag` take `NumericTag.byteValue`.
    #[test]
    fn an_array_takes_a_fraction_held_to_its_range() {
        let mut v = tag("{b:[B;1b]}");
        assert_eq!(path("b").insert(-1, &mut v, &[Nbt::Double(300.7), Nbt::Int(300)]), Ok(1));
        assert_eq!(v, tag("{b:[B;1b,127b,44b]}"));
        assert_eq!(path("b[0]").set(&mut v, &Nbt::Double(-300.0)), Ok(1));
        assert_eq!(v, tag("{b:[B;-128b,127b,44b]}"));
    }

    #[test]
    fn setting_a_path_makes_what_holds_it() {
        let mut v = tag("{}");
        assert_eq!(path("a.b[{id:\"x\"}].n").set(&mut v, &Nbt::Int(3)), Ok(1));
        assert_eq!(v, tag("{a:{b:[{id:\"x\",n:3}]}}"));
        assert_eq!(path("a.b[{id:\"x\"}].n").set(&mut v, &Nbt::Int(3)), Ok(0));
        // `[]` on a list replaces every element that differs.
        let mut v = tag("{l:[1,2,1]}");
        assert_eq!(path("l[]").set(&mut v, &Nbt::Int(1)), Ok(1));
        assert_eq!(v, tag("{l:[1,1,1]}"));
        // An index that is not there makes nothing.
        assert_eq!(path("l[7].x").set(&mut v, &Nbt::Int(1)), Err(PathError::NotFound));
    }

    #[test]
    fn inserting_counts_from_the_end_and_removing_takes_every_match() {
        let mut v = tag("{l:[1,2]}");
        assert_eq!(path("l").insert(-1, &mut v, &[Nbt::Int(8), Nbt::Int(9)]), Ok(1));
        assert_eq!(v, tag("{l:[1,2,8,9]}"));
        assert_eq!(path("l").insert(0, &mut v, &[Nbt::Int(0)]), Ok(1));
        assert_eq!(v, tag("{l:[0,1,2,8,9]}"));
        assert_eq!(path("l").insert(9, &mut v, &[Nbt::Int(0)]), Err(PathError::InvalidIndex));
        assert_eq!(path("l[0]").insert(0, &mut v, &[Nbt::Int(0)]), Err(PathError::ExpectedList));
        assert_eq!(path("l[2]").remove(&mut v), 1);
        assert_eq!(path("l[]").remove(&mut v), 4);
        assert_eq!(v, tag("{l:[]}"));
        let mut v = tag("{l:[{a:1b},{a:1b,b:2},{a:0b}]}");
        assert_eq!(path("l[{a:1b}]").remove(&mut v), 2);
        assert_eq!(v, tag("{l:[{a:0b}]}"));
    }
}

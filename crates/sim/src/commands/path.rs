//! `NbtPathArgument`: paths into NBT, and what the game reads and changes by them.

use super::reader::{CommandError, Parsed, Reader};
use super::snbt::{matches, read_compound};
use rdk_core::nbt::Nbt;

#[derive(Clone, Debug)]
enum Node {
    /// `CompoundChildNode`.
    Key(String),
    /// `MatchObjectNode`: the key, if what it holds is like the pattern.
    MatchKey(String, Nbt),
    /// `MatchRootObjectNode`.
    MatchRoot(Nbt),
    /// `AllElementsNode`.
    All,
    /// `IndexedElementNode`.
    Index(i32),
    /// `MatchElementNode`.
    MatchElement(Nbt),
}

/// `NbtPath`: the nodes, each with the text up to its end.
#[derive(Clone, Debug)]
pub(crate) struct Path {
    nodes: Vec<(Node, String)>,
}

/// The items of a `CollectionTag`.
pub(crate) fn items(tag: &Nbt) -> Option<Vec<Nbt>> {
    Some(match tag {
        Nbt::List(l) => l.clone(),
        Nbt::ByteArray(a) => a.iter().map(|&n| Nbt::Byte(n)).collect(),
        Nbt::IntArray(a) => a.iter().map(|&n| Nbt::Int(n)).collect(),
        Nbt::LongArray(a) => a.iter().map(|&n| Nbt::Long(n)).collect(),
        _ => return None,
    })
}

/// Puts items back into a `CollectionTag`; an array takes only numbers, cut to its type.
fn put_items(tag: &mut Nbt, items: Vec<Nbt>) {
    let ints = |items: Vec<Nbt>| items.iter().filter_map(whole).collect::<Vec<i64>>();
    match tag {
        Nbt::List(l) => *l = items,
        Nbt::ByteArray(a) => *a = fastnbt::ByteArray::new(ints(items).into_iter().map(|n| n as i8).collect()),
        Nbt::IntArray(a) => *a = fastnbt::IntArray::new(ints(items).into_iter().map(|n| n as i32).collect()),
        Nbt::LongArray(a) => *a = fastnbt::LongArray::new(ints(items)),
        _ => {}
    }
}

/// `NumericTag.longValue`.
fn whole(v: &Nbt) -> Option<i64> {
    match v {
        Nbt::Long(n) => Some(*n),
        v => crate::load::number(v).map(|n| n.floor() as i64),
    }
}

/// Whether a `CollectionTag` takes this item (`addTag`, `setTag`).
fn takes(list: &Nbt, item: &Nbt) -> bool {
    matches!(list, Nbt::List(_)) || crate::load::number(item).is_some()
}

/// `NbtPath.isTooDeep`.
pub(crate) fn too_deep(tag: &Nbt, depth: usize) -> bool {
    depth >= 512
        || match tag {
            Nbt::Compound(m) => m.values().any(|v| too_deep(v, depth + 1)),
            Nbt::List(l) => l.iter().any(|v| too_deep(v, depth + 1)),
            _ => false,
        }
}

impl Node {
    fn read(r: &mut Reader, first: bool) -> Parsed<Node> {
        let invalid = "arguments.nbtpath.node.invalid";
        let name = match r.peek() {
            Some('"' | '\'') => r.read_string()?,
            Some('[') => {
                r.skip();
                let node = match r.peek() {
                    Some('{') => Node::MatchElement(read_compound(r)?),
                    Some(']') => Node::All,
                    _ => Node::Index(r.read_int()?),
                };
                r.expect(']')?;
                return Ok(node);
            }
            Some('{') if first => return Ok(Node::MatchRoot(read_compound(r)?)),
            Some('{') => return Err(r.error(invalid)),
            _ => r.read_while(|c| !matches!(c, ' ' | '"' | '\'' | '[' | ']' | '.' | '{' | '}')),
        };
        if name.is_empty() {
            return Err(r.error(invalid));
        }
        Ok(if r.peek() == Some('{') { Node::MatchKey(name, read_compound(r)?) } else { Node::Key(name) })
    }

    /// `createPreferredParentTag`.
    fn parent(&self) -> Nbt {
        match self {
            Node::Key(_) | Node::MatchKey(..) | Node::MatchRoot(_) => Nbt::Compound(Default::default()),
            _ => Nbt::List(Vec::new()),
        }
    }

    /// Which items of a collection the node means.
    fn picks(&self, list: &Nbt, items: &[Nbt]) -> Vec<usize> {
        match self {
            Node::All => (0..items.len()).collect(),
            Node::Index(k) => {
                let k = if *k < 0 { items.len() as i64 + *k as i64 } else { *k as i64 };
                if (0..items.len() as i64).contains(&k) { vec![k as usize] } else { Vec::new() }
            }
            Node::MatchElement(p) if matches!(list, Nbt::List(_)) => {
                (0..items.len()).filter(|&k| matches(p, &items[k])).collect()
            }
            _ => Vec::new(),
        }
    }

    /// The value in a compound that the node means, if it is there and like the pattern.
    fn holds(&self, tag: &Nbt) -> bool {
        match (self, tag) {
            (Node::Key(k), Nbt::Compound(m)) => m.contains_key(k),
            (Node::MatchKey(k, p), Nbt::Compound(m)) => m.get(k).is_some_and(|v| matches(p, v)),
            (Node::MatchRoot(p), Nbt::Compound(_)) => matches(p, tag),
            _ => false,
        }
    }

    /// `getTag`.
    fn get(&self, tag: &Nbt, out: &mut Vec<Nbt>) {
        if let Some(items) = items(tag) {
            out.extend(self.picks(tag, &items).into_iter().map(|k| items[k].clone()));
        } else if self.holds(tag) {
            match (self, tag) {
                (Node::Key(k) | Node::MatchKey(k, _), Nbt::Compound(m)) => out.extend(m.get(k).cloned()),
                _ => out.push(tag.clone()),
            }
        }
    }

    /// `getOrCreateTag`: calls `visit` with each value meant, putting `child` where there is none.
    fn visit(&self, tag: &mut Nbt, child: Option<&Nbt>, visit: &mut dyn FnMut(&mut Nbt) -> Parsed<()>) -> Parsed<()> {
        if let Some(mut items) = items(tag) {
            let mut picked = self.picks(tag, &items);
            if picked.is_empty()
                && let Some(child) = child
            {
                let new = match self {
                    Node::All => Some(child.clone()),
                    Node::MatchElement(p) if matches!(tag, Nbt::List(_)) => Some(p.clone()),
                    _ => None,
                };
                if let Some(new) = new.filter(|new| takes(tag, new)) {
                    picked.push(items.len());
                    items.push(new);
                }
            }
            for k in picked {
                visit(&mut items[k])?;
            }
            put_items(tag, items);
            return Ok(());
        }
        if !self.holds(tag)
            && let (Nbt::Compound(m), Some(child)) = (&mut *tag, child)
        {
            match self {
                Node::Key(k) => _ = m.insert(k.clone(), child.clone()),
                Node::MatchKey(k, p) if !m.contains_key(k) => _ = m.insert(k.clone(), p.clone()),
                _ => {}
            }
        }
        if !self.holds(tag) {
            return Ok(());
        }
        match (self, tag) {
            (Node::Key(k) | Node::MatchKey(k, _), Nbt::Compound(m)) => m.get_mut(k).map_or(Ok(()), visit),
            (_, tag) => visit(tag),
        }
    }

    /// `setTag`: how many values changed.
    fn set(&self, tag: &mut Nbt, value: &Nbt) -> i32 {
        if let Some(mut items) = items(tag) {
            if items.is_empty() && matches!(self, Node::All | Node::MatchElement(_)) {
                // The count is 1 even when an array refuses it.
                if matches!(self, Node::MatchElement(_)) && !matches!(tag, Nbt::List(_)) {
                    return 0;
                }
                if takes(tag, value) {
                    put_items(tag, vec![value.clone()]);
                }
                return 1;
            }
            let changed: Vec<usize> = self.picks(tag, &items).into_iter().filter(|&k| items[k] != *value).collect();
            if changed.is_empty() {
                return 0;
            }
            if !takes(tag, value) {
                if matches!(self, Node::All) {
                    // `list.clear()` comes before the array refuses the first one.
                    put_items(tag, Vec::new());
                }
                return 0;
            }
            changed.iter().for_each(|&k| items[k] = value.clone());
            put_items(tag, items);
            return changed.len() as i32;
        }
        let Nbt::Compound(m) = &mut *tag else { return 0 };
        match self {
            Node::Key(k) => (m.insert(k.clone(), value.clone()).as_ref() != Some(value)) as i32,
            Node::MatchKey(k, p) if m.get(k).is_some_and(|v| matches(p, v) && v != value) => {
                m.insert(k.clone(), value.clone());
                1
            }
            _ => 0,
        }
    }

    /// `removeTag`: how many values went.
    fn remove(&self, tag: &mut Nbt) -> i32 {
        if let Some(mut items) = items(tag) {
            let picked = self.picks(tag, &items);
            for &k in picked.iter().rev() {
                items.remove(k);
            }
            put_items(tag, items);
            return picked.len() as i32;
        }
        match (self, self.holds(tag), tag) {
            (Node::Key(k) | Node::MatchKey(k, _), true, Nbt::Compound(m)) => m.remove(k).is_some() as i32,
            _ => 0,
        }
    }
}

impl Path {
    /// `NbtPathArgument.parse`.
    pub(crate) fn read(r: &mut Reader) -> Parsed<Path> {
        let start = r.cursor;
        let mut nodes = Vec::new();
        while r.peek().is_some_and(|c| c != ' ') {
            let node = Node::read(r, nodes.is_empty())?;
            nodes.push((node, r.slice(start, r.cursor)));
            if r.peek().is_some_and(|c| !matches!(c, ' ' | '[' | '{')) {
                r.expect('.')?;
            }
        }
        Ok(Path { nodes })
    }

    pub(crate) fn text(&self) -> &str {
        self.nodes.last().map_or("", |(_, text)| text)
    }

    fn nothing_found(&self, node: usize) -> CommandError {
        CommandError::failed(format!("arguments.nbtpath.nothing_found: {}", self.nodes[node].1))
    }

    /// `get`: every value meant, of which there must be one.
    pub(crate) fn get(&self, tag: &Nbt) -> Parsed<Vec<Nbt>> {
        let mut found = vec![tag.clone()];
        for (k, (node, _)) in self.nodes.iter().enumerate() {
            let mut next = Vec::new();
            found.iter().for_each(|t| node.get(t, &mut next));
            if next.is_empty() {
                return Err(self.nothing_found(k));
            }
            found = next;
        }
        Ok(found)
    }

    /// `countMatching`.
    pub(crate) fn count(&self, tag: &Nbt) -> i32 {
        self.get(tag).map_or(0, |found| found.len() as i32)
    }

    /// `getOrCreateParents`: `last` gets the last node and each tag it is to act on.
    fn parents(
        &self,
        tag: &mut Nbt,
        create: bool,
        last: &mut dyn FnMut(&Node, &mut Nbt) -> Parsed<()>,
    ) -> Parsed<()> {
        fn descend(
            path: &Path,
            k: usize,
            create: bool,
            tag: &mut Nbt,
            deepest: &mut usize,
            last: &mut dyn FnMut(&Node, &mut Nbt) -> Parsed<()>,
        ) -> Parsed<()> {
            *deepest = k.max(*deepest);
            let node = &path.nodes[k].0;
            if k + 1 == path.nodes.len() {
                return last(node, tag);
            }
            let child = create.then(|| path.nodes[k + 1].0.parent());
            node.visit(tag, child.as_ref(), &mut |t| descend(path, k + 1, create, t, deepest, last))
        }
        // The game fails on a path of no nodes, as two spaces in a row give.
        if self.nodes.is_empty() {
            return Err(CommandError::failed(super::execution::CRASH));
        }
        let mut deepest = 0;
        descend(self, 0, create, tag, &mut deepest, last)?;
        if create && deepest + 1 < self.nodes.len() { Err(self.nothing_found(deepest)) } else { Ok(()) }
    }

    /// `set`: how many values changed.
    pub(crate) fn set(&self, tag: &mut Nbt, value: &Nbt) -> Parsed<i32> {
        if too_deep(value, self.nodes.len()) {
            return Err(CommandError::failed("arguments.nbtpath.too_deep"));
        }
        let mut count = 0;
        self.parents(tag, true, &mut |node, t| {
            count += node.set(t, value);
            Ok(())
        })?;
        Ok(count)
    }

    /// `getOrCreate`: calls `visit` with each value meant.
    pub(crate) fn get_or_create(
        &self,
        tag: &mut Nbt,
        new: &Nbt,
        visit: &mut dyn FnMut(&mut Nbt) -> Parsed<()>,
    ) -> Parsed<()> {
        self.parents(tag, true, &mut |node, t| node.visit(t, Some(new), visit))
    }

    /// `insert`: how many lists the values went into, from the end for a negative index.
    pub(crate) fn insert(&self, index: i32, tag: &mut Nbt, values: &[Nbt]) -> Parsed<i32> {
        if values.iter().any(|v| too_deep(v, self.nodes.len())) {
            return Err(CommandError::failed("arguments.nbtpath.too_deep"));
        }
        let mut count = 0;
        self.get_or_create(tag, &Nbt::List(Vec::new()), &mut |list| {
            let Some(mut held) = items(list) else {
                return Err(CommandError::failed("commands.data.modify.expected_list"));
            };
            let mut at = if index < 0 { held.len() as i64 + index as i64 + 1 } else { index as i64 };
            let before = held.len();
            for v in values.iter().filter(|v| takes(list, v)) {
                if !(0..=held.len() as i64).contains(&at) {
                    return Err(CommandError::failed(format!("commands.data.modify.invalid_index: {at}")));
                }
                held.insert(at as usize, v.clone());
                at += 1;
            }
            count += (held.len() > before) as i32;
            put_items(list, held);
            Ok(())
        })?;
        Ok(count)
    }

    /// `remove`: how many values went.
    pub(crate) fn remove(&self, tag: &mut Nbt) -> Parsed<i32> {
        let mut count = 0;
        self.parents(tag, false, &mut |node, t| {
            count += node.remove(t);
            Ok(())
        })?;
        Ok(count)
    }
}

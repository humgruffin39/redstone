//! A `java.util.HashSet<BlockPos>` that walks its positions in the order the game's would.
//!
//! Tree growth collects positions in hash sets and later walks them, drawing from the generator for
//! each one, so which draw a leaf gets depends on the set's order: the order of its bins, the order
//! within a bin, and, once a bin holds nine positions in a table of 64 or more, the red-black tree
//! the bin becomes, whose root is kept first. This copies that behaviour: `HashMap`'s table, its
//! doubling at three quarters full, list bins, tree bins and their splitting and untreeing.

use rdk_core::Pos;

const TREEIFY_THRESHOLD: usize = 8;
const UNTREEIFY_THRESHOLD: usize = 6;
const MIN_TREEIFY_CAPACITY: usize = 64;

type Link = Option<usize>;

#[derive(Clone, Debug)]
struct Node {
    hash: i32,
    key: Pos,
    next: Link,
    /// Whether this is a `TreeNode`; a bin is a tree bin when its first node is one.
    tree: bool,
    parent: Link,
    left: Link,
    right: Link,
    prev: Link,
    red: bool,
}

/// `BlockPos.hashCode`, spread as `HashMap.hash` does.
fn hash(p: Pos) -> i32 {
    let h = p.y.wrapping_add(p.z.wrapping_mul(31)).wrapping_mul(31).wrapping_add(p.x);
    h ^ ((h as u32) >> 16) as i32
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PosSet {
    table: Vec<Link>,
    nodes: Vec<Node>,
    free: Vec<usize>,
    size: usize,
    threshold: usize,
    /// Two positions with the same hash met in a tree bin, where the game orders them by
    /// `System.identityHashCode`, which no copy can follow.
    pub(crate) tied: bool,
}

#[allow(dead_code)] // Tree growth, which takes positions out again, is next to use the rest.
impl PosSet {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// The positions in the order the set lists them.
    pub(crate) fn list(&self) -> Vec<Pos> {
        self.iter().collect()
    }

    /// Whether any bin has grown into a tree.
    #[cfg(test)]
    pub(crate) fn treed(&self) -> bool {
        self.table.iter().flatten().any(|&n| self.nodes[n].tree)
    }

    pub(crate) fn len(&self) -> usize {
        self.size
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.size == 0
    }

    fn index(&self, h: i32) -> usize {
        (h as u32 as usize) & (self.table.len() - 1)
    }

    fn alloc(&mut self, hash: i32, key: Pos, next: Link, tree: bool) -> usize {
        let n = Node { hash, key, next, tree, parent: None, left: None, right: None, prev: None, red: false };
        match self.free.pop() {
            Some(i) => {
                self.nodes[i] = n;
                i
            }
            None => {
                self.nodes.push(n);
                self.nodes.len() - 1
            }
        }
    }

    fn find(&self, key: Pos) -> Option<(usize, Link)> {
        if self.table.is_empty() {
            return None;
        }
        let i = self.index(hash(key));
        let mut prev = None;
        let mut e = self.table[i];
        while let Some(n) = e {
            if self.nodes[n].key == key {
                return Some((n, prev));
            }
            prev = Some(n);
            e = self.nodes[n].next;
        }
        None
    }

    pub(crate) fn contains(&self, key: Pos) -> bool {
        self.find(key).is_some()
    }

    /// `add`: false when the position is already there.
    pub(crate) fn add(&mut self, key: Pos) -> bool {
        let h = hash(key);
        if self.table.is_empty() {
            self.resize();
        }
        let i = self.index(h);
        match self.table[i] {
            None => {
                let n = self.alloc(h, key, None, false);
                self.table[i] = Some(n);
            }
            Some(first) => {
                if self.nodes[first].key == key {
                    return false;
                }
                if self.nodes[first].tree {
                    if !self.put_tree_val(first, h, key) {
                        return false;
                    }
                } else {
                    let mut p = first;
                    let mut bin_count = 0;
                    loop {
                        match self.nodes[p].next {
                            None => {
                                let n = self.alloc(h, key, None, false);
                                self.nodes[p].next = Some(n);
                                if bin_count >= TREEIFY_THRESHOLD - 1 {
                                    self.treeify_bin(h);
                                }
                                break;
                            }
                            Some(e) => {
                                if self.nodes[e].key == key {
                                    return false;
                                }
                                p = e;
                            }
                        }
                        bin_count += 1;
                    }
                }
            }
        }
        self.size += 1;
        if self.size > self.threshold {
            self.resize();
        }
        true
    }

    /// The position a fresh iterator gives first.
    pub(crate) fn first(&self) -> Option<Pos> {
        self.table.iter().flatten().next().map(|&n| self.nodes[n].key)
    }

    /// The positions in iteration order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = Pos> + '_ {
        self.table.iter().flat_map(move |&head| {
            std::iter::successors(head, move |&n| self.nodes[n].next).map(move |n| self.nodes[n].key)
        })
    }

    /// `Iterator.remove`, which removes without moving a tree bin's root to the front.
    pub(crate) fn remove(&mut self, key: Pos) -> bool {
        let Some((node, prev)) = self.find(key) else { return false };
        let i = self.index(self.nodes[node].hash);
        if self.nodes[node].tree {
            self.remove_tree_node(node, i);
        } else if prev.is_none() {
            self.table[i] = self.nodes[node].next;
        } else {
            self.nodes[prev.unwrap()].next = self.nodes[node].next;
        }
        self.free.push(node);
        self.size -= 1;
        true
    }

    fn resize(&mut self) {
        let old_cap = self.table.len();
        let (new_cap, new_thr) = if old_cap == 0 { (16, 12) } else { (old_cap * 2, self.threshold * 2) };
        let old = std::mem::replace(&mut self.table, vec![None; new_cap]);
        self.threshold = new_thr;
        for (j, head) in old.into_iter().enumerate() {
            let Some(e) = head else { continue };
            if self.nodes[e].next.is_none() {
                let i = self.index(self.nodes[e].hash);
                self.table[i] = Some(e);
            } else if self.nodes[e].tree {
                self.split(e, j, old_cap);
            } else {
                let (mut lo, mut hi): (Vec<usize>, Vec<usize>) = (vec![], vec![]);
                let mut c = Some(e);
                while let Some(n) = c {
                    c = self.nodes[n].next;
                    if self.nodes[n].hash as u32 as usize & old_cap == 0 { lo.push(n) } else { hi.push(n) }
                }
                self.table[j] = self.link(&lo);
                self.table[j + old_cap] = self.link(&hi);
            }
        }
    }

    /// Chains nodes into a list in the given order; the head, if any.
    fn link(&mut self, ns: &[usize]) -> Link {
        for w in ns.windows(2) {
            self.nodes[w[0]].next = Some(w[1]);
        }
        if let Some(&l) = ns.last() {
            self.nodes[l].next = None;
        }
        ns.first().copied()
    }

    fn treeify_bin(&mut self, h: i32) {
        if self.table.len() < MIN_TREEIFY_CAPACITY {
            self.resize();
            return;
        }
        let i = self.index(h);
        let Some(head) = self.table[i] else { return };
        let mut prev = None;
        let mut c = Some(head);
        while let Some(n) = c {
            let node = &mut self.nodes[n];
            node.tree = true;
            node.prev = prev;
            node.parent = None;
            node.left = None;
            node.right = None;
            prev = Some(n);
            c = node.next;
        }
        self.treeify(head);
    }

    /// `TreeNode.treeify`: builds the tree from the bin's list, in list order, then puts the root
    /// first.
    fn treeify(&mut self, head: usize) {
        let mut root: Link = None;
        let mut c = Some(head);
        while let Some(x) = c {
            let next = self.nodes[x].next;
            self.nodes[x].left = None;
            self.nodes[x].right = None;
            match root {
                None => {
                    self.nodes[x].parent = None;
                    self.nodes[x].red = false;
                    root = Some(x);
                }
                Some(r) => {
                    let h = self.nodes[x].hash;
                    let mut p = r;
                    loop {
                        let dir = self.dir(h, self.nodes[p].hash);
                        let xp = p;
                        let child = if dir <= 0 { self.nodes[p].left } else { self.nodes[p].right };
                        match child {
                            Some(ch) => p = ch,
                            None => {
                                self.nodes[x].parent = Some(xp);
                                if dir <= 0 {
                                    self.nodes[xp].left = Some(x);
                                } else {
                                    self.nodes[xp].right = Some(x);
                                }
                                root = Some(self.balance_insertion(r, x));
                                break;
                            }
                        }
                    }
                }
            }
            c = next;
        }
        self.move_root_to_front(root.expect("a root"));
    }

    /// Which way a node of hash `h` goes from one of hash `ph`. Equal hashes of different
    /// positions are broken in the game by identity hash codes (`tieBreakOrder`); those are
    /// marked in `tied`.
    fn dir(&mut self, h: i32, ph: i32) -> i32 {
        if ph > h {
            -1
        } else if ph < h {
            1
        } else {
            self.tied = true;
            -1
        }
    }

    fn put_tree_val(&mut self, first: usize, h: i32, key: Pos) -> bool {
        let mut root = first;
        while let Some(p) = self.nodes[root].parent {
            root = p;
        }
        let mut p = root;
        loop {
            if self.nodes[p].key == key {
                return false;
            }
            let dir = self.dir(h, self.nodes[p].hash);
            let xp = p;
            let child = if dir <= 0 { self.nodes[p].left } else { self.nodes[p].right };
            match child {
                Some(ch) => p = ch,
                None => {
                    if self.iter_bin(first).any(|n| self.nodes[n].key == key) {
                        return false;
                    }
                    let xpn = self.nodes[xp].next;
                    let x = self.alloc(h, key, xpn, true);
                    if dir <= 0 {
                        self.nodes[xp].left = Some(x);
                    } else {
                        self.nodes[xp].right = Some(x);
                    }
                    self.nodes[xp].next = Some(x);
                    self.nodes[x].parent = Some(xp);
                    self.nodes[x].prev = Some(xp);
                    if let Some(n) = xpn {
                        self.nodes[n].prev = Some(x);
                    }
                    let r = self.balance_insertion(root, x);
                    self.move_root_to_front(r);
                    return true;
                }
            }
        }
    }

    fn iter_bin(&self, head: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(Some(head), move |&n| self.nodes[n].next)
    }

    fn move_root_to_front(&mut self, root: usize) {
        let i = self.index(self.nodes[root].hash);
        let first = self.table[i];
        if first != Some(root) {
            self.table[i] = Some(root);
            let rp = self.nodes[root].prev;
            let rn = self.nodes[root].next;
            if let Some(n) = rn {
                self.nodes[n].prev = rp;
            }
            if let Some(p) = rp {
                self.nodes[p].next = rn;
            }
            if let Some(f) = first {
                self.nodes[f].prev = Some(root);
            }
            self.nodes[root].next = first;
            self.nodes[root].prev = None;
        }
    }

    fn red(&self, n: Link) -> bool {
        n.is_some_and(|n| self.nodes[n].red)
    }

    fn rotate_left(&mut self, mut root: usize, p: usize) -> usize {
        if let Some(r) = self.nodes[p].right {
            let rl = self.nodes[r].left;
            self.nodes[p].right = rl;
            if let Some(rl) = rl {
                self.nodes[rl].parent = Some(p);
            }
            let pp = self.nodes[p].parent;
            self.nodes[r].parent = pp;
            match pp {
                None => {
                    root = r;
                    self.nodes[r].red = false;
                }
                Some(pp) => {
                    if self.nodes[pp].left == Some(p) {
                        self.nodes[pp].left = Some(r);
                    } else {
                        self.nodes[pp].right = Some(r);
                    }
                }
            }
            self.nodes[r].left = Some(p);
            self.nodes[p].parent = Some(r);
        }
        root
    }

    fn rotate_right(&mut self, mut root: usize, p: usize) -> usize {
        if let Some(l) = self.nodes[p].left {
            let lr = self.nodes[l].right;
            self.nodes[p].left = lr;
            if let Some(lr) = lr {
                self.nodes[lr].parent = Some(p);
            }
            let pp = self.nodes[p].parent;
            self.nodes[l].parent = pp;
            match pp {
                None => {
                    root = l;
                    self.nodes[l].red = false;
                }
                Some(pp) => {
                    if self.nodes[pp].right == Some(p) {
                        self.nodes[pp].right = Some(l);
                    } else {
                        self.nodes[pp].left = Some(l);
                    }
                }
            }
            self.nodes[l].right = Some(p);
            self.nodes[p].parent = Some(l);
        }
        root
    }

    fn balance_insertion(&mut self, mut root: usize, mut x: usize) -> usize {
        self.nodes[x].red = true;
        loop {
            let Some(mut xp) = self.nodes[x].parent else {
                self.nodes[x].red = false;
                return x;
            };
            if !self.nodes[xp].red {
                return root;
            }
            let Some(mut xpp) = self.nodes[xp].parent else { return root };
            let xppl = self.nodes[xpp].left;
            if Some(xp) == xppl {
                let xppr = self.nodes[xpp].right;
                if self.red(xppr) {
                    self.nodes[xppr.unwrap()].red = false;
                    self.nodes[xp].red = false;
                    self.nodes[xpp].red = true;
                    x = xpp;
                } else {
                    if Some(x) == self.nodes[xp].right {
                        x = xp;
                        root = self.rotate_left(root, x);
                        match self.nodes[x].parent {
                            Some(p) => {
                                xp = p;
                                match self.nodes[p].parent {
                                    Some(pp) => xpp = pp,
                                    None => {
                                        self.nodes[xp].red = false;
                                        continue;
                                    }
                                }
                            }
                            None => continue,
                        }
                    }
                    self.nodes[xp].red = false;
                    self.nodes[xpp].red = true;
                    root = self.rotate_right(root, xpp);
                }
            } else if self.red(xppl) {
                self.nodes[xppl.unwrap()].red = false;
                self.nodes[xp].red = false;
                self.nodes[xpp].red = true;
                x = xpp;
            } else {
                if Some(x) == self.nodes[xp].left {
                    x = xp;
                    root = self.rotate_right(root, x);
                    match self.nodes[x].parent {
                        Some(p) => {
                            xp = p;
                            match self.nodes[p].parent {
                                Some(pp) => xpp = pp,
                                None => {
                                    self.nodes[xp].red = false;
                                    continue;
                                }
                            }
                        }
                        None => continue,
                    }
                }
                self.nodes[xp].red = false;
                self.nodes[xpp].red = true;
                root = self.rotate_left(root, xpp);
            }
        }
    }

    fn balance_deletion(&mut self, mut root: usize, mut x: Link) -> usize {
        loop {
            let Some(xn) = x else { return root };
            if xn == root {
                return root;
            }
            let Some(mut xp) = self.nodes[xn].parent else {
                self.nodes[xn].red = false;
                return xn;
            };
            if self.nodes[xn].red {
                self.nodes[xn].red = false;
                return root;
            }
            if self.nodes[xp].left == Some(xn) {
                let mut xpr = self.nodes[xp].right;
                if self.red(xpr) {
                    self.nodes[xpr.unwrap()].red = false;
                    self.nodes[xp].red = true;
                    root = self.rotate_left(root, xp);
                    match self.nodes[xn].parent {
                        Some(p) => {
                            xp = p;
                            xpr = self.nodes[p].right;
                        }
                        None => {
                            x = None;
                            continue;
                        }
                    }
                }
                match xpr {
                    None => x = Some(xp),
                    Some(s) => {
                        let sl = self.nodes[s].left;
                        let sr = self.nodes[s].right;
                        if !self.red(sr) && !self.red(sl) {
                            self.nodes[s].red = true;
                            x = Some(xp);
                        } else {
                            let mut s = Some(s);
                            let mut xpo = Some(xp);
                            if !self.red(sr) {
                                if let Some(sl) = sl {
                                    self.nodes[sl].red = false;
                                }
                                self.nodes[s.unwrap()].red = true;
                                root = self.rotate_right(root, s.unwrap());
                                xpo = self.nodes[xn].parent;
                                s = xpo.and_then(|p| self.nodes[p].right);
                            }
                            if let Some(s) = s {
                                self.nodes[s].red = xpo.is_some_and(|p| self.nodes[p].red);
                                if let Some(sr) = self.nodes[s].right {
                                    self.nodes[sr].red = false;
                                }
                            }
                            if let Some(p) = xpo {
                                self.nodes[p].red = false;
                                root = self.rotate_left(root, p);
                            }
                            x = Some(root);
                        }
                    }
                }
            } else {
                let mut xpl = self.nodes[xp].left;
                if self.red(xpl) {
                    self.nodes[xpl.unwrap()].red = false;
                    self.nodes[xp].red = true;
                    root = self.rotate_right(root, xp);
                    match self.nodes[xn].parent {
                        Some(p) => {
                            xp = p;
                            xpl = self.nodes[p].left;
                        }
                        None => {
                            x = None;
                            continue;
                        }
                    }
                }
                match xpl {
                    None => x = Some(xp),
                    Some(s) => {
                        let sl = self.nodes[s].left;
                        let sr = self.nodes[s].right;
                        if !self.red(sl) && !self.red(sr) {
                            self.nodes[s].red = true;
                            x = Some(xp);
                        } else {
                            let mut s = Some(s);
                            let mut xpo = Some(xp);
                            if !self.red(sl) {
                                if let Some(sr) = sr {
                                    self.nodes[sr].red = false;
                                }
                                self.nodes[s.unwrap()].red = true;
                                root = self.rotate_left(root, s.unwrap());
                                xpo = self.nodes[xn].parent;
                                s = xpo.and_then(|p| self.nodes[p].left);
                            }
                            if let Some(s) = s {
                                self.nodes[s].red = xpo.is_some_and(|p| self.nodes[p].red);
                                if let Some(sl) = self.nodes[s].left {
                                    self.nodes[sl].red = false;
                                }
                            }
                            if let Some(p) = xpo {
                                self.nodes[p].red = false;
                                root = self.rotate_right(root, p);
                            }
                            x = Some(root);
                        }
                    }
                }
            }
        }
    }

    /// `TreeNode.removeTreeNode` with `movable` false, as `Iterator.remove` calls it.
    fn remove_tree_node(&mut self, p: usize, index: usize) {
        let succ = self.nodes[p].next;
        let pred = self.nodes[p].prev;
        let first = match pred {
            None => {
                self.table[index] = succ;
                succ
            }
            Some(pr) => {
                self.nodes[pr].next = succ;
                self.table[index]
            }
        };
        if let Some(s) = succ {
            self.nodes[s].prev = pred;
        }
        let Some(first) = first else { return };
        let mut root = first;
        while let Some(pp) = self.nodes[root].parent {
            root = pp;
        }
        let pl = self.nodes[p].left;
        let pr = self.nodes[p].right;
        let replacement;
        if let (Some(pl), Some(pr)) = (pl, pr) {
            let mut s = pr;
            while let Some(sl) = self.nodes[s].left {
                s = sl;
            }
            let c = self.nodes[s].red;
            self.nodes[s].red = self.nodes[p].red;
            self.nodes[p].red = c;
            let sr = self.nodes[s].right;
            let pp = self.nodes[p].parent;
            if s == pr {
                self.nodes[p].parent = Some(s);
                self.nodes[s].right = Some(p);
            } else {
                let sp = self.nodes[s].parent;
                self.nodes[p].parent = sp;
                if let Some(sp) = sp {
                    if self.nodes[sp].left == Some(s) {
                        self.nodes[sp].left = Some(p);
                    } else {
                        self.nodes[sp].right = Some(p);
                    }
                }
                self.nodes[s].right = Some(pr);
                self.nodes[pr].parent = Some(s);
            }
            self.nodes[p].left = None;
            self.nodes[p].right = sr;
            if let Some(sr) = sr {
                self.nodes[sr].parent = Some(p);
            }
            self.nodes[s].left = Some(pl);
            self.nodes[pl].parent = Some(s);
            self.nodes[s].parent = pp;
            match pp {
                None => root = s,
                Some(pp) => {
                    if self.nodes[pp].left == Some(p) {
                        self.nodes[pp].left = Some(s);
                    } else {
                        self.nodes[pp].right = Some(s);
                    }
                }
            }
            replacement = sr.unwrap_or(p);
        } else {
            replacement = pl.or(pr).unwrap_or(p);
        }
        if replacement != p {
            let pp = self.nodes[p].parent;
            self.nodes[replacement].parent = pp;
            match pp {
                None => {
                    root = replacement;
                    self.nodes[replacement].red = false;
                }
                Some(pp) => {
                    if self.nodes[pp].left == Some(p) {
                        self.nodes[pp].left = Some(replacement);
                    } else {
                        self.nodes[pp].right = Some(replacement);
                    }
                }
            }
            self.nodes[p].left = None;
            self.nodes[p].right = None;
            self.nodes[p].parent = None;
        }
        if !self.nodes[p].red {
            self.balance_deletion(root, Some(replacement));
        }
        if replacement == p {
            let pp = self.nodes[p].parent.take();
            if let Some(pp) = pp {
                if self.nodes[pp].left == Some(p) {
                    self.nodes[pp].left = None;
                } else if self.nodes[pp].right == Some(p) {
                    self.nodes[pp].right = None;
                }
            }
        }
    }

    /// `TreeNode.split` on resizing: the bin's list splits in order between `index` and
    /// `index + bit`; a half of six or fewer becomes a plain list, and a larger half is treed
    /// again if the other half took any nodes.
    fn split(&mut self, head: usize, index: usize, bit: usize) {
        let (mut lo, mut hi): (Vec<usize>, Vec<usize>) = (vec![], vec![]);
        let mut c = Some(head);
        while let Some(n) = c {
            c = self.nodes[n].next;
            if self.nodes[n].hash as u32 as usize & bit == 0 { lo.push(n) } else { hi.push(n) }
        }
        for (half, other, at) in [(&lo, &hi, index), (&hi, &lo, index + bit)] {
            if half.is_empty() {
                continue;
            }
            let h = self.link(half);
            let mut prev = None;
            for &n in half.iter() {
                self.nodes[n].prev = prev;
                prev = Some(n);
            }
            self.table[at] = h;
            if half.len() <= UNTREEIFY_THRESHOLD {
                for &n in half.iter() {
                    let node = &mut self.nodes[n];
                    node.tree = false;
                    node.parent = None;
                    node.left = None;
                    node.right = None;
                    node.prev = None;
                }
            } else if !other.is_empty() {
                self.treeify(h.expect("a head"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Positions put into and taken from a real `HashSet`, and the orders it listed them in, from
    /// a small Java program run on the JDK: see the head of `tests/data/jhash.txt`.
    #[test]
    fn adds_pops_and_lists_positions_as_java_does() {
        let text = include_str!("../tests/data/jhash.txt");
        let mut lines = text.lines().filter(|l| !l.starts_with('#'));
        let mut set = PosSet::new();
        let mut treed = false;
        while let Some(op) = lines.next() {
            let mut it = op.split(' ');
            let kind = it.next().unwrap();
            let nums: Vec<i32> = it.map(|n| n.parse().unwrap()).collect();
            match kind {
                "add" => {
                    set.add(Pos::new(nums[0], nums[1], nums[2]));
                    treed |= set.treed();
                    continue;
                }
                "pop" => {
                    let f = set.first().expect("a first");
                    assert!(set.remove(f));
                    continue;
                }
                "clear" => {
                    set = PosSet::new();
                    continue;
                }
                "check" => {}
                _ => panic!("{kind}"),
            }
            let want = lines.next().expect("an order line");
            let got: Vec<String> = set.iter().map(|p| format!("{},{},{}", p.x, p.y, p.z)).collect();
            assert_eq!(got.join(" "), want, "after {op}");
            assert_eq!(set.len(), got.len());
        }
        assert!(treed, "some bin grew into a tree");
        assert!(!set.tied);
    }
}

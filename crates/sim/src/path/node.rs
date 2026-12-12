//! The search's nodes and the path it gives: `Node`, `Target`, `BinaryHeap` and `Path`.

use super::PathType;
use rdk_core::Pos;

/// `Node`: a block a mob may stand in, with the search's costs for it. In a search the nodes
/// live in one list and `came_from` is an index into it.
#[derive(Clone, Copy, Debug)]
pub struct Node {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub(crate) heap_idx: i32,
    pub g: f32,
    pub h: f32,
    pub f: f32,
    pub(crate) came_from: Option<usize>,
    pub closed: bool,
    pub walked_distance: f32,
    pub cost_malus: f32,
    pub path_type: PathType,
}

impl Node {
    pub fn new(x: i32, y: i32, z: i32) -> Node {
        Node {
            x,
            y,
            z,
            heap_idx: -1,
            g: 0.0,
            h: 0.0,
            f: 0.0,
            came_from: None,
            closed: false,
            walked_distance: 0.0,
            cost_malus: 0.0,
            path_type: PathType::Blocked,
        }
    }

    /// `Node.createHash`, which the search's node map is keyed on: two positions with the same
    /// hash share one node.
    pub fn create_hash(x: i32, y: i32, z: i32) -> i32 {
        (y & 0xff)
            | ((x & 32767) << 8)
            | ((z & 32767) << 24)
            | if x < 0 { i32::MIN } else { 0 }
            | if z < 0 { 32768 } else { 0 }
    }

    pub fn pos(&self) -> Pos {
        Pos::new(self.x, self.y, self.z)
    }

    /// `Node.cloneAndMove`.
    pub fn clone_and_move(&self, x: i32, y: i32, z: i32) -> Node {
        Node { x, y, z, ..*self }
    }

    /// `Node.distanceTo(Node)`, in floats.
    pub fn distance_to(&self, x: i32, y: i32, z: i32) -> f32 {
        let (xd, yd, zd) = ((x - self.x) as f32, (y - self.y) as f32, (z - self.z) as f32);
        (xd * xd + yd * yd + zd * zd).sqrt()
    }

    /// `Node.distanceToXZ`, in floats.
    pub fn distance_to_xz(&self, x: i32, z: i32) -> f32 {
        let (xd, zd) = ((x - self.x) as f32, (z - self.z) as f32);
        (xd * xd + zd * zd).sqrt()
    }

    /// `Node.distanceManhattan`, in floats.
    pub fn distance_manhattan(&self, x: i32, y: i32, z: i32) -> f32 {
        let (xd, yd, zd) = ((x - self.x).abs() as f32, (y - self.y).abs() as f32, (z - self.z).abs() as f32);
        xd + yd + zd
    }

    /// `Node.equals`: the same hash and the same position.
    pub fn same_as(&self, o: &Node) -> bool {
        self.x == o.x && self.y == o.y && self.z == o.z
    }

    /// `Node.inOpenSet`.
    pub fn in_open_set(&self) -> bool {
        self.heap_idx >= 0
    }
}

/// `Target`: a block the search heads for, with the node that came closest to it.
#[derive(Clone, Debug)]
pub(crate) struct Target {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    best_heuristic: f32,
    pub best_node: Option<usize>,
    pub reached: bool,
    /// The block the caller asked for, which the path keeps as its target.
    pub asked: Pos,
}

impl Target {
    pub fn new(at: &Node, asked: Pos) -> Target {
        Target { x: at.x, y: at.y, z: at.z, best_heuristic: f32::MAX, best_node: None, reached: false, asked }
    }

    /// `Target.updateBest`.
    pub fn update_best(&mut self, h: f32, node: usize) {
        if h < self.best_heuristic {
            self.best_heuristic = h;
            self.best_node = Some(node);
        }
    }

    pub fn hash(&self) -> i32 {
        Node::create_hash(self.x, self.y, self.z)
    }
}

/// `BinaryHeap`: the open set, a heap on `f` over node indices.
#[derive(Default)]
pub(crate) struct BinaryHeap {
    heap: Vec<usize>,
}

impl BinaryHeap {
    pub fn is_empty(&self) -> bool {
        self.heap.is_empty()
    }

    /// `BinaryHeap.insert`.
    pub fn insert(&mut self, nodes: &mut [Node], n: usize) {
        assert!(nodes[n].heap_idx < 0, "OW KNOWS!");
        self.heap.push(n);
        nodes[n].heap_idx = (self.heap.len() - 1) as i32;
        self.up_heap(nodes, self.heap.len() - 1);
    }

    /// `BinaryHeap.pop`.
    pub fn pop(&mut self, nodes: &mut [Node]) -> usize {
        let popped = self.heap.swap_remove(0);
        if !self.heap.is_empty() {
            self.down_heap(nodes, 0);
        }
        nodes[popped].heap_idx = -1;
        popped
    }

    /// `BinaryHeap.changeCost`.
    pub fn change_cost(&mut self, nodes: &mut [Node], n: usize, cost: f32) {
        let old = nodes[n].f;
        nodes[n].f = cost;
        let i = nodes[n].heap_idx as usize;
        if cost < old {
            self.up_heap(nodes, i);
        } else {
            self.down_heap(nodes, i);
        }
    }

    fn up_heap(&mut self, nodes: &mut [Node], mut idx: usize) {
        let node = self.heap[idx];
        let cost = nodes[node].f;
        while idx > 0 {
            let parent_idx = (idx - 1) >> 1;
            let parent = self.heap[parent_idx];
            if !(cost < nodes[parent].f) {
                break;
            }
            self.heap[idx] = parent;
            nodes[parent].heap_idx = idx as i32;
            idx = parent_idx;
        }
        self.heap[idx] = node;
        nodes[node].heap_idx = idx as i32;
    }

    fn down_heap(&mut self, nodes: &mut [Node], mut idx: usize) {
        let node = self.heap[idx];
        let cost = nodes[node].f;
        let size = self.heap.len();
        loop {
            let left_idx = 1 + (idx << 1);
            let right_idx = left_idx + 1;
            if left_idx >= size {
                break;
            }
            let left = self.heap[left_idx];
            let left_cost = nodes[left].f;
            let (right, right_cost) = if right_idx >= size {
                (None, f32::INFINITY)
            } else {
                (Some(self.heap[right_idx]), nodes[self.heap[right_idx]].f)
            };
            if left_cost < right_cost {
                if !(left_cost < cost) {
                    break;
                }
                self.heap[idx] = left;
                nodes[left].heap_idx = idx as i32;
                idx = left_idx;
            } else {
                if !(right_cost < cost) {
                    break;
                }
                let right = right.expect("a right child cheaper than the node");
                self.heap[idx] = right;
                nodes[right].heap_idx = idx as i32;
                idx = right_idx;
            }
        }
        self.heap[idx] = node;
        nodes[node].heap_idx = idx as i32;
    }
}

/// `Path`: the nodes to walk, the block asked for and how far along the mob is.
#[derive(Clone, Debug)]
pub struct Path {
    pub nodes: Vec<Node>,
    next_node_index: usize,
    target: Pos,
    dist_to_target: f32,
    reached: bool,
}

impl Path {
    pub fn new(nodes: Vec<Node>, target: Pos, reached: bool) -> Path {
        let dist_to_target = nodes.last().map_or(f32::MAX, |n| n.distance_manhattan(target.x, target.y, target.z));
        Path { nodes, next_node_index: 0, target, dist_to_target, reached }
    }

    pub fn advance(&mut self) {
        self.next_node_index += 1;
    }

    pub fn not_started(&self) -> bool {
        self.next_node_index == 0
    }

    pub fn is_done(&self) -> bool {
        self.next_node_index >= self.nodes.len()
    }

    pub fn end_node(&self) -> Option<&Node> {
        self.nodes.last()
    }

    pub fn node(&self, i: usize) -> &Node {
        &self.nodes[i]
    }

    /// `Path.truncateNodes`.
    pub fn truncate_nodes(&mut self, index: usize) {
        self.nodes.truncate(index);
    }

    pub fn replace_node(&mut self, index: usize, with: Node) {
        self.nodes[index] = with;
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn next_node_index(&self) -> usize {
        self.next_node_index
    }

    pub fn set_next_node_index(&mut self, i: usize) {
        self.next_node_index = i;
    }

    /// `Path.getEntityPosAtNode`: where a mob of `width` aims for at node `index`.
    pub fn entity_pos_at_node(&self, width: f32, index: usize) -> [f64; 3] {
        let n = &self.nodes[index];
        let half = (width + 1.0) as i32 as f64 * 0.5;
        [n.x as f64 + half, n.y as f64, n.z as f64 + half]
    }

    pub fn next_entity_pos(&self, width: f32) -> [f64; 3] {
        self.entity_pos_at_node(width, self.next_node_index)
    }

    pub fn node_pos(&self, index: usize) -> Pos {
        self.nodes[index].pos()
    }

    pub fn next_node_pos(&self) -> Pos {
        self.node_pos(self.next_node_index)
    }

    pub fn next_node(&self) -> &Node {
        &self.nodes[self.next_node_index]
    }

    pub fn previous_node(&self) -> Option<&Node> {
        self.next_node_index.checked_sub(1).map(|i| &self.nodes[i])
    }

    /// `Path.sameAs`: the same nodes, by position.
    pub fn same_as(&self, o: Option<&Path>) -> bool {
        o.is_some_and(|o| {
            self.nodes.len() == o.nodes.len() && self.nodes.iter().zip(&o.nodes).all(|(a, b)| a.same_as(b))
        })
    }

    /// `Path.canReach`: whether the search reached the target.
    pub fn can_reach(&self) -> bool {
        self.reached
    }

    /// `Path.getTarget`: the block asked for.
    pub fn target(&self) -> Pos {
        self.target
    }

    /// `Path.getDistToTarget`: the last node's manhattan distance to the target.
    pub fn dist_to_target(&self) -> f32 {
        self.dist_to_target
    }

    /// The nodes' positions.
    pub fn positions(&self) -> Vec<Pos> {
        self.nodes.iter().map(Node::pos).collect()
    }
}

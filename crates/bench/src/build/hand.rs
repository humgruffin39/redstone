//! Where a person stands and what they click to put a block somewhere.

use rdk_core::data::flags;
use rdk_core::{Area, Axis, Dir, Pos};
use rdk_sim::blocks::Kind;
use rdk_sim::{Click, Eyes, Sim};
use serde::Serialize;
use std::collections::{HashMap, VecDeque};

/// `Attributes.BLOCK_INTERACTION_RANGE` of a survival player: how far its eyes reach.
const REACH: f64 = 4.5;
/// The eye heights of `Player.POSES`: standing, and sneaking.
const EYES: [f64; 2] = [1.62, 1.27];
/// How far around a build a person walks.
const MARGIN: i32 = 5;

/// One click of a person's hand: where the feet are, where the eyes look, what they meet.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Hand {
    pub feet: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    /// The block clicked, its face, and the point on it.
    pub block: Pos,
    pub face: Dir,
    pub hit: [f64; 3],
    /// Whether to sneak, so the block clicked does not answer the click itself.
    pub sneak: bool,
    /// Whether nothing is there to stand on: scaffolding or a pillar is needed first.
    pub scaffold: bool,
}

impl Hand {
    /// The way the person looks: level, unless looking steeply.
    pub fn look(&self) -> Dir {
        self.click().ordered_by_nearest()[0]
    }

    /// Where on the face the click has to land, when its middle would not do: `the upper part of `.
    pub fn spot(&self) -> String {
        let at = [self.block.x, self.block.y, self.block.z];
        let part = |k: usize, low: &'static str, high: &'static str| {
            let f = self.hit[k] - at[k] as f64;
            if f < 0.3 {
                Some(low)
            } else if f > 0.7 {
                Some(high)
            } else {
                None
            }
        };
        let on = |k: usize| (self.face.axis() as usize) != k;
        let mut said: Vec<&str> = Vec::new();
        said.extend(part(1, "lower", "upper").filter(|_| on(1)));
        said.extend(part(2, "north", "south").filter(|_| on(2)));
        said.extend(part(0, "west", "east").filter(|_| on(0)));
        if said.is_empty() { String::new() } else { format!("the {} part of ", said.join(" ")) }
    }

    fn click(&self) -> Click {
        Click {
            clicked: self.block,
            face: self.face,
            hit: self.hit,
            look: Dir::North,
            pitch: self.pitch,
            sneak: self.sneak,
            supported: true,
            rot: Some((self.yaw, self.pitch)),
        }
    }
}

/// What the click is for.
pub(super) enum Aim<'a> {
    /// The item that places `block` is to go to `at`, in a state that `fits`.
    Place { at: Pos, block: u32, item: &'a str, fits: &'a dyn Fn(u32) -> bool },
    /// The block at `at` itself is clicked, on one of these faces.
    Use { at: Pos, faces: &'a [Dir], item: Option<&'a str> },
    /// A bucket is emptied so that the fluid lands at `at`.
    Pour { at: Pos, lava: bool },
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Cell {
    /// Where the feet are above the cell's floor, when there is room for a body.
    room: Option<f32>,
    /// There is room only for one who sneaks.
    low: bool,
    /// Something under the feet carries them.
    footing: bool,
    /// Outside is within reach on foot, or by scaffolding.
    open: bool,
}

/// The places around a build where a person can get to and stand.
#[derive(Clone)]
pub(super) struct Access {
    area: Area,
    cells: Vec<Cell>,
}

impl Access {
    pub fn new(sim: &Sim, build: Area, floor: i32) -> Access {
        let area = Area::new(
            // A hole one block deep may be dug to stand in.
            Pos::new(build.min.x - MARGIN, floor - 1, build.min.z - MARGIN),
            Pos::new(build.max.x + MARGIN, build.max.y + MARGIN, build.max.z + MARGIN),
        );
        let mut a = Access { area, cells: vec![Cell::default(); area.volume()] };
        for p in area.iter() {
            a.cells[area.index(p)] = look_at(sim, p);
        }
        a.flood();
        a
    }

    fn get(&self, p: Pos) -> Option<&Cell> {
        self.area.contains(p).then(|| &self.cells[self.area.index(p)])
    }

    /// Whether a person can get to the cell `p`.
    pub fn open(&self, p: Pos) -> bool {
        self.get(p).is_some_and(|c| c.open)
    }

    /// Looks again at the places where blocks changed.
    pub fn refresh(&mut self, sim: &Sim, changed: impl IntoIterator<Item = Pos>) {
        let mut flood = false;
        for p in changed {
            // A body two blocks high meets the block from the two cells below it, and stands on it
            // from the cell above.
            for q in [p.above(), p, p.below(), p.below().below()] {
                if !self.area.contains(q) {
                    continue;
                }
                let i = self.area.index(q);
                let was = self.cells[i];
                let now = Cell { open: was.open, ..look_at(sim, q) };
                self.cells[i] = now;
                match (was.room.is_some(), now.room.is_some()) {
                    (true, false) => {
                        self.cells[i].open = false;
                        flood |= was.open && !self.joined_around(q);
                    }
                    (false, true) => flood = true,
                    _ => {}
                }
            }
        }
        if flood {
            self.flood();
        }
    }

    /// Whether the open cells right around `p` still reach each other without it, so that closing
    /// it cuts nothing off.
    fn joined_around(&self, p: Pos) -> bool {
        let near = Area::point(p).grow(1);
        let open = |q: Pos| self.open(q);
        let Some(first) = near.iter().find(|q| open(*q)) else { return true };
        let mut seen = vec![first];
        let mut next = 0;
        while let Some(&q) = seen.get(next) {
            next += 1;
            for d in Dir::ALL {
                let r = q.offset(d);
                if near.contains(r) && open(r) && !seen.contains(&r) {
                    seen.push(r);
                }
            }
        }
        near.iter().filter(|q| open(*q)).count() == seen.len()
    }

    /// Finds again which cells are open, from the corner above everything.
    fn flood(&mut self) {
        for c in &mut self.cells {
            c.open = false;
        }
        let mut queue = VecDeque::from([self.area.max]);
        while let Some(p) = queue.pop_front() {
            if !self.area.contains(p) {
                continue;
            }
            let i = self.area.index(p);
            if self.cells[i].open || self.cells[i].room.is_none() {
                continue;
            }
            self.cells[i].open = true;
            queue.extend(Dir::ALL.map(|d| p.offset(d)));
        }
    }

    /// The places to stand from which `at` may be in reach, the easiest first: with footing, near
    /// where the feet are now, near `at`.
    fn stands(&self, at: Pos, feet: [f64; 3]) -> Vec<([f64; 3], bool, bool)> {
        let around = Area::new(at - Pos::new(4, 6, 4), at + Pos::new(4, 4, 4));
        let to = [at.x as f64 + 0.5, at.y as f64 + 0.5, at.z as f64 + 0.5];
        let far = |a: [f64; 3], b: [f64; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>();
        let mut out = Vec::new();
        for p in around.iter() {
            let Some(Cell { room: Some(up), low, footing, open: true }) = self.get(p) else { continue };
            let f = [p.x as f64 + 0.5, p.y as f64 + *up as f64, p.z as f64 + 0.5];
            // Farther than the reach and a block's half diagonal, no face is in reach.
            if far([f[0], f[1] + EYES[0], f[2]], to) > (REACH + 0.87).powi(2) {
                continue;
            }
            let walk = far(f, feet).sqrt();
            let cost =
                if *footing { 0.0 } else { 100.0 } + if *low { 20.0 } else { 0.0 } + walk + far(f, to).sqrt() / 2.0;
            out.push((cost, f, *low, *footing));
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.into_iter().map(|(_, f, low, footing)| (f, low, footing)).collect()
    }
}

/// What a body finds in the cell `p`.
fn look_at(sim: &Sim, p: Pos) -> Cell {
    let none = Cell::default();
    let s = sim.get(p);
    if harmful(sim, p) || harmful(sim, p.above()) || reacts_to_feet(sim, p) || reacts_to_feet(sim, p.below()) {
        return none;
    }
    let top = |p: Pos| sim.data().boxes(sim.get(p)).iter().fold(0.0f64, |t, b| t.max(b[4]));
    let up = if sim.data().state(s).has(flags::EMPTY_COLLISION) { 0.0 } else { top(p) };
    // Anything lower than a step is stood on; the rest is in the way.
    if up > 0.6 {
        return none;
    }
    let feet = [p.x as f64 + 0.5, p.y as f64 + up, p.z as f64 + 0.5];
    let low = !sim.room_for_player(feet, false);
    if low && !sim.room_for_player(feet, true) {
        return none;
    }
    Cell { room: Some(up as f32), low, footing: up > 0.0 || top(p.below()) >= 1.0, open: false }
}

/// Whether a body there would set something off or be hurt.
fn harmful(sim: &Sim, p: Pos) -> bool {
    let s = sim.get(p);
    let info = sim.data().block_of(s);
    sim.kind(s) == Kind::PressurePlate
        || matches!(
            info.id.trim_start_matches("minecraft:"),
            "tripwire"
                | "lava"
                | "fire"
                | "soul_fire"
                | "powder_snow"
                | "sweet_berry_bush"
                | "cobweb"
                | "nether_portal"
                | "end_portal"
                | "wither_rose"
                | "water"
                | "bubble_column"
        )
        || info.id.ends_with("campfire")
}

/// Whether the block at `p` hurts or answers one who steps on it.
fn reacts_to_feet(sim: &Sim, p: Pos) -> bool {
    matches!(
        sim.data().block_of(sim.get(p)).id.trim_start_matches("minecraft:"),
        "magma_block"
            | "cactus"
            | "redstone_ore"
            | "deepslate_redstone_ore"
            | "big_dripleaf"
            | "turtle_egg"
            | "sculk_sensor"
            | "calibrated_sculk_sensor"
            | "sculk_shrieker"
    )
}

/// The points worth clicking on a face of a block: the middle of each of its boxes, then nearer to
/// the edges, which decide slabs, stairs and hinges.
fn points(eyes: &Eyes, sim: &Sim, block: Pos, face: Dir, held: Option<&str>, edges: bool) -> Vec<[f64; 3]> {
    let along: &[f64] = if edges { &[0.03, 0.5, 0.97] } else { &[0.5, 0.2, 0.8] };
    let origin = [block.x as f64, block.y as f64, block.z as f64];
    let k = match face.axis() {
        Axis::X => 0,
        Axis::Y => 1,
        Axis::Z => 2,
    };
    let (i, j) = ((k + 1) % 3, (k + 2) % 3);
    let positive = matches!(face, Dir::Up | Dir::South | Dir::East);
    // Nothing shows of a face right against a whole block.
    let covered = eyes.fills(block.offset(face));
    let mut out = Vec::new();
    for b in sim.outline(block, held) {
        if covered && if positive { b[k + 3] >= 1.0 } else { b[k] <= 0.0 } {
            continue;
        }
        for &u in along {
            for &v in along {
                let mut p = [0.0; 3];
                p[k] = origin[k] + if positive { b[k + 3] } else { b[k] };
                p[i] = origin[i] + b[i] + (b[i + 3] - b[i]) * u;
                p[j] = origin[j] + b[j] + (b[j + 3] - b[j]) * v;
                out.push(p);
            }
        }
    }
    out
}

/// The angles that look from `eye` at `to`, in degrees.
fn angles(eye: [f64; 3], to: [f64; 3]) -> (f32, f32) {
    let d = [to[0] - eye[0], to[1] - eye[1], to[2] - eye[2]];
    let flat = (d[0] * d[0] + d[2] * d[2]).sqrt();
    let yaw = if flat < 1.0e-9 { 0.0 } else { (-d[0]).atan2(d[2]).to_degrees() };
    (yaw as f32, (-d[1]).atan2(flat).to_degrees() as f32)
}

/// Finds a place to stand and a click that does what `aim` asks, the easiest first.
pub(super) fn find(sim: &Sim, access: &Access, feet: [f64; 3], aim: &Aim) -> Option<Hand> {
    // Only then close up to the block, on the edges of its faces, and sneaking to look up more.
    search(sim, access, feet, aim, false)
        .or_else(|| matches!(aim, Aim::Place { .. }).then(|| search(sim, access, feet, aim, true)).flatten())
}

/// How far beside the line of sight nothing may be in the way.
const NEAR: f64 = 0.002;

/// A block and face to click, the points on it, and whether to sneak.
type Target = (Pos, Dir, Vec<[f64; 3]>, &'static [bool]);

fn search(sim: &Sim, access: &Access, feet: [f64; 3], aim: &Aim, close: bool) -> Option<Hand> {
    let data = sim.data();
    let solid = |p: Pos| !data.state(sim.get(p)).has(flags::AIR) && sim.kind(sim.get(p)) != Kind::Liquid;
    let water = !matches!(aim, Aim::Pour { lava: true, .. });
    let holds_water = |p: Pos| water && data.get(sim.get(p), "waterlogged").is_some();
    let (at, held) = match aim {
        Aim::Place { at, item, .. } => (*at, Some(*item)),
        Aim::Use { at, item, .. } => (*at, *item),
        Aim::Pour { at, .. } => (*at, None),
    };
    let eyes = Eyes::new(sim, held);
    // Each block and face to click, the points on it, and whether to sneak.
    let mut targets: Vec<Target> = Vec::new();
    let mut add = |block: Pos, face: Dir, sneak: &'static [bool]| {
        targets.push((block, face, points(&eyes, sim, block, face, held, close), sneak));
    };
    match aim {
        Aim::Place { block, .. } => {
            let chest = sim.kind(data.blocks[*block as usize].default_state) == Kind::Chest;
            let around = Dir::ALL.map(|face| (at.offset(face.opposite()), face));
            // A block already there takes more of the same item: slabs, candles.
            let more = Dir::ALL.map(|face| (at, face));
            for (b, face) in around.into_iter().chain(more).filter(|(b, _)| solid(*b)) {
                let sneak: &[bool] = match (sim.answers_clicks(b), chest) {
                    (true, _) => &[true],
                    (false, chest) if chest || close => &[false, true],
                    _ => &[false],
                };
                add(b, face, sneak);
            }
        }
        Aim::Use { faces, .. } => faces.iter().for_each(|&f| add(at, f, &[false])),
        // Water goes into a block that can hold it, else in front of the face clicked.
        Aim::Pour { .. } if holds_water(at) => Dir::ALL.into_iter().for_each(|f| add(at, f, &[false])),
        Aim::Pour { .. } => {
            // `BucketItem.use` puts water into any `LiquidBlockContainer` it clicks, and it is lost
            // on the plants that stand in water.
            let plant = |p: Pos| {
                let id = data.block_of(sim.get(p)).id.trim_start_matches("minecraft:");
                water && matches!(id, "kelp" | "kelp_plant" | "seagrass" | "tall_seagrass")
            };
            for face in Dir::ALL {
                let b = at.offset(face.opposite());
                if solid(b) && !holds_water(b) && !plant(b) {
                    add(b, face, if sim.answers_clicks(b) { &[true] } else { &[false] });
                }
            }
        }
    }
    if targets.is_empty() {
        return None;
    }
    let mut stands = access.stands(at, feet);
    if matches!(aim, Aim::Pour { .. }) && holds_water(at) {
        // `BucketItem.emptyContents` puts nothing into a block for one who sneaks, as one has to
        // where there is no room to stand.
        stands.retain(|s| !s.1);
    }
    if matches!(aim, Aim::Place { .. }) {
        let filled = |f: &[f64; 3]| {
            let y = f[1].floor() as i32;
            f[0].floor() as i32 == at.x && f[2].floor() as i32 == at.z && (y == at.y || y + 1 == at.y)
        };
        stands.retain(|s| !filled(&s.0));
    }
    // What a click gives depends on where it lands, the order of the ways the person looks and, for
    // signs and heads, the sixteenth of a turn.
    let turns = |block: u32| data.blocks[block as usize].props.iter().any(|p| p.0 == "rotation");
    let turns = matches!(aim, Aim::Place { block, .. } if turns(*block));
    let mut known: HashMap<(usize, usize, bool, [Dir; 6], i32), bool> = HashMap::new();
    for (mut feet, low, footing) in stands {
        if close {
            for (k, c) in [(0, at.x), (2, at.z)] {
                let d = c as f64 + 0.5 - feet[k];
                feet[k] += if d == 0.0 { 0.0 } else { 0.19 * d.signum() };
            }
            // Something in the cell, such as an open trapdoor, may leave room in its middle only.
            if !sim.room_for_player(feet, low) {
                continue;
            }
        }
        for (t, (block, face, points, sneaks)) in targets.iter().enumerate() {
            for &sneak in *sneaks {
                let eye = [feet[0], feet[1] + EYES[usize::from(sneak || low)], feet[2]];
                for (n, &hit) in points.iter().enumerate() {
                    let d: [f64; 3] = std::array::from_fn(|k| hit[k] - eye[k]);
                    let v = face.vec();
                    let toward = d[0] * v.x as f64 + d[1] * v.y as f64 + d[2] * v.z as f64;
                    // From behind the face, or out of reach.
                    if toward >= -1.0e-6 || d.iter().map(|x| x * x).sum::<f64>() > (REACH - 0.05).powi(2) {
                        continue;
                    }
                    let (yaw, pitch) = angles(eye, hit);
                    let sneak = sneak || low;
                    let hand = Hand { feet, yaw, pitch, block: *block, face: *face, hit, sneak, scaffold: !footing };
                    if let Aim::Place { block, fits, .. } = aim {
                        let click = hand.click();
                        let sixteenth = if turns { (yaw / 22.5).round() as i32 } else { 0 };
                        let key = (t, n, sneak, click.ordered_by_nearest(), sixteenth);
                        let gives = || sim.state_for_click(*block, at, &click).is_some_and(fits);
                        if !*known.entry(key).or_insert_with(gives) {
                            continue;
                        }
                    }
                    // Past the very edge of another block it is chance which of the two is clicked.
                    let clear = [[0.0; 3], [NEAR, 0.0, 0.0], [-NEAR, 0.0, 0.0], [0.0, NEAR, 0.0]]
                        .into_iter()
                        .chain([[0.0, -NEAR, 0.0], [0.0, 0.0, NEAR], [0.0, 0.0, -NEAR]])
                        .all(|o| {
                            let from = std::array::from_fn(|k| eye[k] + o[k]);
                            let past = std::array::from_fn(|k| eye[k] + d[k] * 1.01 + o[k]);
                            // Shifted along the face's own axis the end may fall short of the face.
                            let along = o.iter().zip([v.x, v.y, v.z]).any(|(o, v)| *o != 0.0 && v != 0);
                            along || eyes.sight(from, past).is_some_and(|s| s.pos == *block && s.face == *face)
                        });
                    if clear {
                        return Some(hand);
                    }
                }
            }
        }
    }
    None
}

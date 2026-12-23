//! `EnderDragon`: the boss, with its eight parts, its phases (`boss/enderdragon/phases`), the
//! node graph it flies between, crystal healing, the blocks it flies through, and its death.
//!
//! The dragon of the End's fight ([`crate::dragon_fight`]) also flies round the outer ring of
//! nodes; any other keeps to the inner rings. The parts are kept by the dragon, not among the
//! level's entities: projectiles, attacks and explosions ask for them with
//! [`Sim::dragon_parts_in`], as `Level.getEntities` adds them, and other searches pass them by.

use crate::Sim;
use crate::entity::{Aabb, EntityKind, intersects};
use crate::living::DamageSource;
use crate::mob::sensing::{Targeting, inflate};
use crate::mob::util::{atan2, cos, sin, wrap_degrees};
use crate::mob::{MobExt, MobKind};
use crate::path::{BinaryHeap, Node, Path};
use crate::still::Cloud;
use crate::vibration::{Context, GameEvent, Source};
use rdk_core::Pos;

/// `minecraft:ender_dragon`.
#[derive(Debug)]
pub struct EnderDragon;

/// `EnderDragonPhase`, in id order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragonPhase {
    HoldingPattern,
    StrafePlayer,
    LandingApproach,
    Landing,
    Takeoff,
    SittingFlaming,
    SittingScanning,
    SittingAttacking,
    ChargingPlayer,
    Dying,
    Hover,
}

impl DragonPhase {
    const ALL: [DragonPhase; 11] = [
        DragonPhase::HoldingPattern,
        DragonPhase::StrafePlayer,
        DragonPhase::LandingApproach,
        DragonPhase::Landing,
        DragonPhase::Takeoff,
        DragonPhase::SittingFlaming,
        DragonPhase::SittingScanning,
        DragonPhase::SittingAttacking,
        DragonPhase::ChargingPlayer,
        DragonPhase::Dying,
        DragonPhase::Hover,
    ];

    /// `getId`, the `DragonPhase` tag.
    pub fn id(self) -> i32 {
        self as i32
    }

    /// `EnderDragonPhase.getById`: the holding pattern for an unknown id.
    pub fn by_id(id: i32) -> DragonPhase {
        if (0..11).contains(&id) { DragonPhase::ALL[id as usize] } else { DragonPhase::HoldingPattern }
    }

    /// `isSitting`: the three sitting phases, and hovering.
    pub fn is_sitting(self) -> bool {
        matches!(
            self,
            DragonPhase::SittingFlaming
                | DragonPhase::SittingScanning
                | DragonPhase::SittingAttacking
                | DragonPhase::Hover
        )
    }

    /// `getFlySpeed`.
    fn fly_speed(self) -> f32 {
        match self {
            DragonPhase::Landing => 1.5,
            DragonPhase::ChargingPlayer | DragonPhase::Dying => 3.0,
            DragonPhase::Hover => 1.0,
            _ => 0.6,
        }
    }
}

/// `EnderDragonPart`: a named box that follows the dragon, made with its own entity id.
#[derive(Clone, Debug)]
pub struct Part {
    pub name: &'static str,
    pub width: f32,
    pub height: f32,
    pub id: u64,
    pub pos: [f64; 3],
    pub old: [f64; 3],
}

impl Part {
    /// `getBoundingBox`: `EntityDimensions.makeBoundingBox` at its place.
    pub fn aabb(&self) -> Aabb {
        let w = (self.width / 2.0) as f64;
        let h = self.height as f64;
        let p = self.pos;
        [p[0] - w, p[1], p[2] - w, p[0] + w, p[1] + h, p[2] + w]
    }

    /// `getY(scale)`.
    fn y_at(&self, scale: f64) -> f64 {
        self.pos[1] + self.height as f64 * scale
    }
}

/// The parts the constructor makes, in `subEntities` order.
const PARTS: [(&str, f32, f32); 8] = [
    ("head", 1.0, 1.0),
    ("neck", 3.0, 3.0),
    ("body", 5.0, 3.0),
    ("tail", 2.0, 2.0),
    ("tail", 2.0, 2.0),
    ("tail", 2.0, 2.0),
    ("wing", 4.0, 2.0),
    ("wing", 4.0, 2.0),
];
const HEAD: usize = 0;
const NECK: usize = 1;
const BODY: usize = 2;
const TAIL1: usize = 3;
const WING1: usize = 6;
const WING2: usize = 7;

/// `nodeAdjacency`: which nodes each node leads to, as bits.
const ADJACENCY: [i32; 24] = [
    6146, 8197, 8202, 16404, 32808, 32848, 65696, 131392, 131712, 263424, 526848, 525313, 1581057, 3166214, 2138120,
    6373424, 4358208, 12910976, 9044480, 9706496, 15216640, 13688832, 11763712, 8257536,
];

/// Each phase's own fields, kept across its uses as the phase manager keeps its instances.
#[derive(Clone, Debug, Default)]
pub struct Phases {
    holding_path: Option<Path>,
    holding_target: Option<[f64; 3]>,
    holding_clockwise: bool,
    strafe_charge: i32,
    strafe_path: Option<Path>,
    strafe_target: Option<[f64; 3]>,
    strafe_attack: Option<u64>,
    strafe_clockwise: bool,
    approach_path: Option<Path>,
    approach_target: Option<[f64; 3]>,
    landing_target: Option<[f64; 3]>,
    takeoff_first_tick: bool,
    takeoff_path: Option<Path>,
    takeoff_target: Option<[f64; 3]>,
    flame_ticks: i32,
    flame_count: i32,
    flame: Option<u64>,
    scanning_time: i32,
    attacking_ticks: i32,
    charge_target: Option<[f64; 3]>,
    charge_time: i32,
    death_target: Option<[f64; 3]>,
    death_time: i32,
    hover_target: Option<[f64; 3]>,
}

/// What a dragon keeps.
#[derive(Clone, Debug)]
pub struct DragonExt {
    pub parts: Vec<Part>,
    pub flap_time: f32,
    pub o_flap_time: f32,
    pub in_wall: bool,
    /// `dragonDeathTime`.
    pub death_time: i32,
    pub y_rot_a: f32,
    pub nearest_crystal: Option<u64>,
    pub fight_origin: Pos,
    /// Whether `dragonFight` is set: it is the dragon of the End's fight.
    pub in_fight: bool,
    pub sitting_damage: f32,
    /// `nodes`, worked out the first time they are needed.
    pub nodes: Option<Vec<Node>>,
    /// `flightHistory`: the samples and the head.
    pub history: Vec<(f64, f32)>,
    pub history_head: i32,
    pub phase: DragonPhase,
    pub phases: Phases,
    /// The part being struck, while something acts on that part and not on the dragon.
    struck: Option<usize>,
}

impl MobExt for DragonExt {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl DragonExt {
    /// `DragonFlightHistory.get(delay)`.
    fn sample(&self, delay: i32) -> (f64, f32) {
        self.history[((self.history_head - delay) & 63) as usize]
    }

    /// `DragonFlightHistory.record`.
    fn record(&mut self, y: f64, y_rot: f32) {
        if self.history_head < 0 {
            self.history.fill((y, y_rot));
        }
        self.history_head += 1;
        if self.history_head == 64 {
            self.history_head = 0;
        }
        self.history[self.history_head as usize] = (y, y_rot);
    }
}

/// `Mth.wrapDegrees(double)`.
fn wrap_degrees_d(a: f64) -> f64 {
    let mut r = a % 360.0;
    if r >= 180.0 {
        r -= 360.0;
    }
    if r < -180.0 {
        r += 360.0;
    }
    r
}

/// `Vec3.normalize`.
fn normalize(v: [f64; 3]) -> [f64; 3] {
    let d = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if d < 1.0e-5f32 as f64 { [0.0; 3] } else { [v[0] / d, v[1] / d, v[2] / d] }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `Vec3i.distToCenterSqr(position)`.
fn dist_to_center_sqr(p: Pos, at: [f64; 3]) -> f64 {
    let (dx, dy, dz) = (p.x as f64 + 0.5 - at[0], p.y as f64 + 0.5 - at[1], p.z as f64 + 0.5 - at[2]);
    dx * dx + dy * dy + dz * dz
}

/// `Node.distanceToSqr(Node)`, in floats.
fn node_dist_sqr(a: &Node, b: &Node) -> f32 {
    let (xd, yd, zd) = ((b.x - a.x) as f32, (b.y - a.y) as f32, (b.z - a.z) as f32);
    xd * xd + yd * yd + zd * zd
}

fn node_dist(a: &Node, b: &Node) -> f32 {
    a.distance_to(b.x, b.y, b.z)
}

/// The target node index for a holding pattern: one of the outer twelve in a fight with
/// crystals, or one of the inner eight.
fn ring(target: i32, outer: bool) -> usize {
    if outer { target.rem_euclid(12) as usize } else { inner_ring(target) }
}

fn inner_ring(target: i32) -> usize {
    (((target - 12) & 7) + 12) as usize
}

impl Sim {
    fn dragon(&self, i: usize) -> &DragonExt {
        self.mob_ext::<DragonExt>(i).expect("a dragon")
    }

    fn dragon_mut(&mut self, i: usize) -> &mut DragonExt {
        self.mob_ext_mut::<DragonExt>(i).expect("a dragon")
    }

    fn dragon_ext_of(&self, uid: u64) -> Option<&DragonExt> {
        self.index_of(uid).and_then(|i| self.mob_ext::<DragonExt>(i))
    }

    /// The dragon's phase (`getPhaseManager().getCurrentPhase().getPhase()`).
    pub fn dragon_phase(&self, uid: u64) -> Option<DragonPhase> {
        self.dragon_ext_of(uid).map(|d| d.phase)
    }

    /// `getPhaseManager().setPhase`, as the `DragonPhase` tag sets it.
    pub fn dragon_set_phase(&mut self, uid: u64, phase: DragonPhase) {
        if let Some(i) = self.index_of(uid)
            && self.mob_ext::<DragonExt>(i).is_some()
        {
            self.dragon_phase_to(i, phase);
        }
    }

    /// `EnderDragonPhase.getById`, for a phase from saved data: an unknown one holds the pattern.
    pub(crate) fn dragon_load_phase(&mut self, i: usize, id: i32) {
        let phase = usize::try_from(id).ok().and_then(|k| DragonPhase::ALL.get(k).copied());
        self.dragon_phase_to(i, phase.unwrap_or(DragonPhase::HoldingPattern));
    }

    /// `setDragonFight`.
    pub(crate) fn dragon_set_in_fight(&mut self, uid: u64) {
        if let Some(i) = self.index_of(uid).filter(|&i| self.mob_ext::<DragonExt>(i).is_some()) {
            self.dragon_mut(i).in_fight = true;
        }
    }

    /// `getDragonFight().aliveCrystals()`, `None` without a fight.
    fn dragon_crystals(&self, i: usize) -> Option<i32> {
        self.dragon_fight().filter(|_| self.dragon(i).in_fight).map(|f| f.alive_crystals)
    }

    /// The first node that counts for a path: the outer ring only with crystals about.
    fn dragon_first_node(&self, i: usize) -> usize {
        if self.dragon_crystals(i).unwrap_or(0) == 0 { 12 } else { 0 }
    }

    /// `setFightOrigin`: where its podium is.
    pub fn dragon_set_fight_origin(&mut self, uid: u64, origin: Pos) {
        if let Some(i) = self.index_of(uid) {
            self.dragon_mut(i).fight_origin = origin;
        }
    }

    /// What `Level.getEntities(except, area)` adds after the entities themselves: the dragon
    /// parts in `area`, by dragon and part, but for `except`'s own. The game goes through them by
    /// a hash of their ids; here they are in `subEntities` order.
    pub(crate) fn dragon_parts_in(&self, area: &Aabb, except: Option<usize>) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for i in 0..self.entities.len() {
            let e = &self.entities[i];
            if Some(i) == except || !e.alive || !matches!(e.kind, EntityKind::Living(_)) || !self.is_dragon(i) {
                continue;
            }
            let parts = self.dragon(i).parts.iter().enumerate();
            out.extend(parts.filter(|(_, p)| intersects(area, &p.aabb())).map(|(k, _)| (i, k)));
        }
        out
    }

    fn is_dragon(&self, i: usize) -> bool {
        self.is_living(i) && self.living(i).id == "minecraft:ender_dragon"
    }

    /// `ServerLevel.getEntityOrPart`: an entity, or a dragon and which of its parts has the id.
    pub(crate) fn entity_or_part(&self, id: u64) -> Option<(usize, Option<usize>)> {
        self.index_of(id).map(|i| (i, None)).or_else(|| {
            let mut dragons = (0..self.entities.len()).filter(|&i| self.entities[i].alive && self.is_dragon(i));
            dragons.find_map(|i| Some((i, Some(self.dragon(i).parts.iter().position(|p| p.id == id)?))))
        })
    }

    /// Runs `act`, in which what is done to dragon `i` is done to its part `part`, if any.
    pub(crate) fn striking<T>(&mut self, i: usize, part: Option<usize>, act: impl FnOnce(&mut Sim) -> T) -> T {
        let Some(part) = part else { return act(self) };
        let dragon = self.entities[i].uid;
        self.dragon_mut(i).struck = Some(part);
        let out = act(self);
        if let Some(i) = self.index_of(dragon) {
            self.dragon_mut(i).struck = None;
        }
        out
    }

    /// The part of `i` being struck, if it is a dragon struck on a part.
    pub(crate) fn struck_part(&self, i: usize) -> Option<&Part> {
        if !self.is_dragon(i) {
            return None;
        }
        let d = self.dragon(i);
        d.struck.map(|k| &d.parts[k])
    }

    /// Whether what is struck is a `LivingEntity`, which a dragon's part is not.
    pub(crate) fn strikes_living(&self, i: usize) -> bool {
        self.is_living(i) && self.struck_part(i).is_none()
    }

    pub(crate) fn dragon_part_id(&self, i: usize, part: usize) -> u64 {
        self.dragon(i).parts[part].id
    }

    /// The box of entity `i`, or of its part `part`.
    pub(crate) fn box_of(&self, i: usize, part: Option<usize>) -> Aabb {
        part.map_or_else(|| self.entities[i].aabb(), |k| self.dragon(i).parts[k].aabb())
    }

    /// Where entity `i`, or its part `part`, is.
    pub(crate) fn spot_of(&self, i: usize, part: Option<usize>) -> [f64; 3] {
        part.map_or_else(|| self.entities[i].pos, |k| self.dragon(i).parts[k].pos)
    }

    /// `getY(scale)` of entity `i`, or of its part `part`.
    pub(crate) fn y_of(&self, i: usize, part: Option<usize>, scale: f64) -> f64 {
        let e = &self.entities[i];
        part.map_or_else(|| e.pos[1] + e.size().1 as f64 * scale, |k| self.dragon(i).parts[k].y_at(scale))
    }

    /// The dragon's parts (`getSubEntities`).
    pub fn dragon_parts(&self, uid: u64) -> Vec<Part> {
        self.dragon_ext_of(uid).map(|d| d.parts.clone()).unwrap_or_default()
    }

    /// `nearestCrystal`, the crystal that heals it.
    pub fn dragon_nearest_crystal(&self, uid: u64) -> Option<u64> {
        self.dragon_ext_of(uid).and_then(|d| d.nearest_crystal)
    }

    /// `dragonDeathTime`.
    pub fn dragon_death_time(&self, uid: u64) -> Option<i32> {
        self.dragon_ext_of(uid).map(|d| d.death_time)
    }

    /// `yRotA`, how fast it is turning.
    pub fn dragon_y_rot_a(&self, uid: u64) -> Option<f32> {
        self.dragon_ext_of(uid).map(|d| d.y_rot_a)
    }

    /// The place its phase flies it to (`getFlyTargetLocation`).
    pub fn dragon_fly_target(&self, uid: u64) -> Option<[f64; 3]> {
        self.index_of(uid).filter(|&i| self.mob_ext::<DragonExt>(i).is_some()).and_then(|i| self.dragon_target_of(i))
    }

    /// `onCrystalDestroyed(level, crystal, pos, source)`, which the dragon fight calls when one
    /// of its crystals at `pos` goes: hurt in the head for 10 if it was the healing one, and a
    /// holding dragon turns on the player who did it, or the nearest within 64 of `pos`.
    pub fn dragon_on_crystal_destroyed(&mut self, uid: u64, crystal: u64, pos: Pos, src: &DamageSource) {
        let Some(i) = self.index_of(uid).filter(|&i| self.mob_ext::<DragonExt>(i).is_some()) else { return };
        let by_player = src.causing.and_then(|u| self.met(u)).filter(|&j| self.is_player(j));
        let player = by_player.or_else(|| {
            // `CRYSTAL_DESTROY_TARGETING`: for combat, within 64.
            let t = Targeting::combat().range(64.0);
            self.nearest_player_targeted(&t, None, [pos.x as f64, pos.y as f64, pos.z as f64])
        });
        if self.dragon(i).nearest_crystal == Some(crystal) {
            let causing = player.map(|j| self.entities[j].uid);
            // `damageSources().explosion(crystal, player)`.
            let kind = if causing.is_some() { "minecraft:player_explosion" } else { "minecraft:explosion" };
            let s = DamageSource { kind, direct: Some(crystal), causing, at: None };
            self.dragon_hurt_part(i, HEAD, &s, 10.0);
        }
        if self.dragon(i).phase == DragonPhase::HoldingPattern
            && let Some(p) = player
            && self.can_attack(i, p)
        {
            self.dragon_strafe_player(i, p);
        }
    }

    /// `EnderDragonPhaseManager.setPhase`: the old phase's `end`, then the new one's `begin`.
    fn dragon_phase_to(&mut self, i: usize, to: DragonPhase) {
        let from = self.dragon(i).phase;
        if from == to {
            return;
        }
        // `end`: only the flaming phase has one, which takes its flame away.
        if from == DragonPhase::SittingFlaming
            && let Some(f) = self.dragon_mut(i).phases.flame.take()
            && let Some(j) = self.index_of(f)
        {
            self.remove_entity(j);
        }
        self.dragon_mut(i).phase = to;
        let ph = &mut self.dragon_mut(i).phases;
        // `begin`.
        match to {
            DragonPhase::HoldingPattern => {
                ph.holding_path = None;
                ph.holding_target = None;
            }
            DragonPhase::StrafePlayer => {
                ph.strafe_charge = 0;
                ph.strafe_target = None;
                ph.strafe_path = None;
                ph.strafe_attack = None;
            }
            DragonPhase::LandingApproach => {
                ph.approach_path = None;
                ph.approach_target = None;
            }
            DragonPhase::Landing => ph.landing_target = None,
            DragonPhase::Takeoff => {
                ph.takeoff_first_tick = true;
                ph.takeoff_path = None;
                ph.takeoff_target = None;
            }
            DragonPhase::SittingFlaming => {
                ph.flame_ticks = 0;
                ph.flame_count += 1;
            }
            DragonPhase::SittingScanning => ph.scanning_time = 0,
            DragonPhase::SittingAttacking => ph.attacking_ticks = 0,
            DragonPhase::ChargingPlayer => {
                ph.charge_target = None;
                ph.charge_time = 0;
            }
            DragonPhase::Dying => {
                ph.death_target = None;
                ph.death_time = 0;
            }
            DragonPhase::Hover => ph.hover_target = None,
        }
    }

    /// `getFlyTargetLocation` of the current phase.
    fn dragon_target_of(&self, i: usize) -> Option<[f64; 3]> {
        let d = self.dragon(i);
        let ph = &d.phases;
        match d.phase {
            DragonPhase::HoldingPattern => ph.holding_target,
            DragonPhase::StrafePlayer => ph.strafe_target,
            DragonPhase::LandingApproach => ph.approach_target,
            DragonPhase::Landing => ph.landing_target,
            DragonPhase::Takeoff => ph.takeoff_target,
            DragonPhase::SittingFlaming | DragonPhase::SittingScanning | DragonPhase::SittingAttacking => None,
            DragonPhase::ChargingPlayer => ph.charge_target,
            DragonPhase::Dying => ph.death_target,
            DragonPhase::Hover => ph.hover_target,
        }
    }

    /// `getTurnSpeed` of the current phase.
    fn dragon_turn_speed(&self, i: usize) -> f32 {
        let v = self.entities[i].vel;
        let rot_speed = (v[0] * v[0] + v[2] * v[2]).sqrt() as f32 + 1.0;
        let dist = rot_speed.min(40.0);
        if self.dragon(i).phase == DragonPhase::Landing { dist / rot_speed } else { 0.7 / dist / rot_speed }
    }

    /// The egg's place: `getHeightmapPos(type, getPodiumLocation(fightOrigin))`.
    fn dragon_egg(&self, i: usize, no_leaves: bool) -> Pos {
        let origin = self.dragon(i).fight_origin;
        self.heightmap_pos(origin, no_leaves)
    }

    /// `getHeadLookVector(1.0F)`.
    fn dragon_head_look(&self, i: usize) -> [f64; 3] {
        let phase = self.dragon(i).phase;
        let l = self.living(i);
        if phase == DragonPhase::Landing || phase == DragonPhase::Takeoff {
            let egg = self.dragon_egg(i, true);
            let dist = ((dist_to_center_sqr(egg, self.entities[i].pos).sqrt() as f32) / 4.0).max(1.0);
            let y_offset = 6.0 / dist;
            crate::shooter::view_vector(-y_offset * 1.5 * 5.0, l.y_rot)
        } else if phase.is_sitting() {
            crate::shooter::view_vector(-45.0, l.y_rot)
        } else {
            crate::shooter::view_vector(l.x_rot, l.y_rot)
        }
    }

    /// The node graph, worked out the first time: twelve nodes on a ring of 60, eight on 40 and
    /// four on 20, each at least at 73 and above the ground there.
    fn dragon_init_nodes(&mut self, i: usize) {
        if self.dragon(i).nodes.is_some() {
            return;
        }
        let pi = std::f32::consts::PI;
        let mut nodes = Vec::with_capacity(24);
        for n in 0..24 {
            let mut y_adjust = 5;
            let (r, step, k) = if n < 12 {
                (60.0f32, pi / 12.0, n)
            } else if n < 20 {
                y_adjust += 10;
                (40.0, pi / 8.0, n - 12)
            } else {
                (20.0, pi / 4.0, n - 20)
            };
            let a = 2.0f32 * (-pi + step * k as f32);
            let x = (r * cos(a as f64)).floor() as i32;
            let z = (r * sin(a as f64)).floor() as i32;
            let y = 73.max(self.heightmap_pos(Pos::new(x, 0, z), true).y + y_adjust);
            nodes.push(Node::new(x, y, z));
        }
        self.dragon_mut(i).nodes = Some(nodes);
    }

    /// `findClosestNode()`: the nearest of the inner twelve nodes to where it is.
    fn dragon_closest_node(&mut self, i: usize) -> usize {
        self.dragon_init_nodes(i);
        let p = self.entities[i].pos;
        self.dragon_closest_node_at(i, p[0], p[1], p[2])
    }

    /// `findClosestNode(x, y, z)`.
    fn dragon_closest_node_at(&self, i: usize, x: f64, y: f64, z: f64) -> usize {
        let here = Node::new(x.floor() as i32, y.floor() as i32, z.floor() as i32);
        let mut best = 10000.0f32;
        let mut index = 0;
        if let Some(nodes) = &self.dragon(i).nodes {
            for (k, n) in nodes.iter().enumerate().skip(self.dragon_first_node(i)) {
                let d = node_dist_sqr(n, &here);
                if d < best {
                    best = d;
                    index = k;
                }
            }
        }
        index
    }

    /// `findPath(startIndex, endIndex, finalNode)`: A* over the node graph, with
    /// `last` put after the end if given; the way to the closest node reached if the end is not.
    fn dragon_find_path(&mut self, i: usize, start: usize, end: usize, last: Option<Node>) -> Option<Path> {
        self.dragon_init_nodes(i);
        let mut nodes = self.dragon(i).nodes.clone().expect("the nodes");
        for n in nodes.iter_mut() {
            n.closed = false;
            n.f = 0.0;
            n.g = 0.0;
            n.h = 0.0;
            n.came_from = None;
            n.heap_idx = -1;
        }
        let (from, to) = (start, end);
        nodes[from].g = 0.0;
        nodes[from].h = node_dist(&nodes[from], &nodes[to]);
        nodes[from].f = nodes[from].h;
        let mut open = BinaryHeap::default();
        open.insert(&mut nodes, from);
        let mut closest = from;
        let minimum = self.dragon_first_node(i);
        while !open.is_empty() {
            let n = open.pop(&mut nodes);
            if nodes[n].same_as(&nodes[to]) {
                return Some(dragon_reconstruct(&nodes, n, last));
            }
            if node_dist(&nodes[n], &nodes[to]) < node_dist(&nodes[closest], &nodes[to]) {
                closest = n;
            }
            nodes[n].closed = true;
            for k in minimum..24 {
                if ADJACENCY[n] & (1 << k) > 0 && !nodes[k].closed {
                    let tentative = nodes[n].g + node_dist(&nodes[n], &nodes[k]);
                    if !nodes[k].in_open_set() || tentative < nodes[k].g {
                        nodes[k].came_from = Some(n);
                        nodes[k].g = tentative;
                        nodes[k].h = node_dist(&nodes[k], &nodes[to]);
                        if nodes[k].in_open_set() {
                            let cost = nodes[k].g + nodes[k].h;
                            open.change_cost(&mut nodes, k, cost);
                        } else {
                            nodes[k].f = nodes[k].g + nodes[k].h;
                            open.insert(&mut nodes, k);
                        }
                    }
                }
            }
        }
        if closest == from { None } else { Some(dragon_reconstruct(&nodes, closest, last)) }
    }

    /// `navigateToNextPathNode` of the holding, strafing and approaching phases: the next node,
    /// at a random height up to 20 above it.
    fn dragon_next_node_target(&mut self, i: usize, path: &mut Option<Path>) -> Option<[f64; 3]> {
        let p = path.as_mut().filter(|p| !p.is_done())?;
        let c = p.next_node_pos();
        p.advance();
        Some([c.x as f64, self.dragon_random_y(i, c.y), c.z as f64])
    }

    /// `current.getY() + random.nextFloat() * 20.0F`, drawn again while below the node.
    fn dragon_random_y(&mut self, i: usize, y: i32) -> f64 {
        loop {
            // RANDOM: `this.dragon.getRandom().nextFloat() * 20.0F`, in a loop while below.
            let t = (y as f32 + self.entities[i].random.next_float() * 20.0) as f64;
            if t >= y as f64 {
                return t;
            }
        }
    }

    /// The node after the current one round the `outer` or inner ring, sometimes across the ring and the
    /// other way round (`random.nextInt(8) == 0`).
    fn dragon_ring_path(&mut self, i: usize, clockwise: &mut bool, outer: bool) -> Option<Path> {
        let current = self.dragon_closest_node(i);
        let mut target = current as i32;
        // RANDOM: `this.dragon.getRandom().nextInt(8) == 0`.
        if self.entities[i].random.next_int(8) == 0 {
            *clockwise = !*clockwise;
            target = current as i32 + 6;
        }
        if *clockwise {
            target += 1;
        } else {
            target -= 1;
        }
        let mut path = self.dragon_find_path(i, current, ring(target, outer), None);
        if let Some(p) = path.as_mut() {
            p.advance();
        }
        path
    }

    /// `DragonHoldingPatternPhase.strafePlayer`.
    fn dragon_strafe_player(&mut self, i: usize, player: usize) {
        self.dragon_phase_to(i, DragonPhase::StrafePlayer);
        self.dragon_strafe_set_target(i, player);
    }

    /// `DragonStrafePlayerPhase.setTarget`.
    fn dragon_strafe_set_target(&mut self, i: usize, t: usize) {
        self.dragon_mut(i).phases.strafe_attack = Some(self.entities[t].uid);
        let current = self.dragon_closest_node(i);
        let tp = self.entities[t].pos;
        let target = self.dragon_closest_node_at(i, tp[0], tp[1], tp[2]);
        let (fx, fz) = (tp[0].floor() as i32, tp[2].floor() as i32);
        let p = self.entities[i].pos;
        let (xd, zd) = (fx as f64 - p[0], fz as f64 - p[2]);
        let sd = (xd * xd + zd * zd).sqrt();
        let ho = (0.4f32 as f64 + sd / 80.0 - 1.0).min(10.0);
        let fy = (tp[1] + ho).floor() as i32;
        let mut path = self.dragon_find_path(i, current, target, Some(Node::new(fx, fy, fz)));
        if let Some(p) = path.as_mut() {
            p.advance();
            let t = self.dragon_next_node_target(i, &mut path);
            if t.is_some() {
                self.dragon_mut(i).phases.strafe_target = t;
            }
        }
        self.dragon_mut(i).phases.strafe_path = path;
    }

    /// `doServerTick` of the current phase.
    fn dragon_phase_tick(&mut self, i: usize) {
        match self.dragon(i).phase {
            DragonPhase::HoldingPattern => self.dragon_tick_holding(i),
            DragonPhase::StrafePlayer => self.dragon_tick_strafe(i),
            DragonPhase::LandingApproach => self.dragon_tick_approach(i),
            DragonPhase::Landing => self.dragon_tick_landing(i),
            DragonPhase::Takeoff => self.dragon_tick_takeoff(i),
            DragonPhase::SittingFlaming => self.dragon_tick_flaming(i),
            DragonPhase::SittingScanning => self.dragon_tick_scanning(i),
            DragonPhase::SittingAttacking => {
                let ph = &mut self.dragon_mut(i).phases;
                let was = ph.attacking_ticks;
                ph.attacking_ticks += 1;
                if was >= 40 {
                    self.dragon_phase_to(i, DragonPhase::SittingFlaming);
                }
            }
            DragonPhase::ChargingPlayer => self.dragon_tick_charge(i),
            DragonPhase::Dying => self.dragon_tick_dying(i),
            DragonPhase::Hover => {
                if self.dragon(i).phases.hover_target.is_none() {
                    let p = self.entities[i].pos;
                    self.dragon_mut(i).phases.hover_target = Some(p);
                }
            }
        }
    }

    /// Whether a phase's target is reached or out of reach: within 10 or beyond 150 blocks, or
    /// it ran into something.
    fn dragon_needs_new_target(&self, i: usize, target: Option<[f64; 3]>, collisions: bool) -> bool {
        let d = target.map_or(0.0, |t| crate::mob::util::dist_sqr(t, self.entities[i].pos));
        let e = &self.entities[i];
        d < 100.0 || d > 22500.0 || collisions && (e.horizontal_collision || e.vertical_collision)
    }

    /// `DragonHoldingPatternPhase.doServerTick`.
    fn dragon_tick_holding(&mut self, i: usize) {
        let target = self.dragon(i).phases.holding_target;
        if !self.dragon_needs_new_target(i, target, true) {
            return;
        }
        // `findNewTarget`.
        let mut path = self.dragon_mut(i).phases.holding_path.take();
        if path.as_ref().is_some_and(|p| p.is_done()) {
            let egg = self.dragon_egg(i, true);
            let crystals = self.dragon_crystals(i).unwrap_or(0);
            // RANDOM: `this.dragon.getRandom().nextInt(crystals + 3) == 0`.
            if self.entities[i].random.next_int(crystals + 3) == 0 {
                self.dragon_mut(i).phases.holding_path = path;
                self.dragon_phase_to(i, DragonPhase::LandingApproach);
                return;
            }
            // `NEW_TARGET_TARGETING`: for combat, through walls.
            let t = Targeting::combat().ignore_line_of_sight();
            let at = [egg.x as f64, egg.y as f64, egg.z as f64];
            let player = self.nearest_player_targeted(&t, Some(i), at);
            let dist_sqr = match player {
                Some(p) => dist_to_center_sqr(egg, self.entities[p].pos) / 512.0,
                None => 64.0,
            };
            if let Some(p) = player {
                // RANDOM: `nextInt((int)(distSqr + 2.0)) == 0 || nextInt(crystals + 2) == 0`.
                let r = &mut self.entities[i].random;
                if r.next_int((dist_sqr + 2.0) as i32) == 0 || r.next_int(crystals + 2) == 0 {
                    self.dragon_mut(i).phases.holding_path = path;
                    self.dragon_strafe_player(i, p);
                    return;
                }
            }
        }
        if path.as_ref().is_none_or(|p| p.is_done()) {
            let mut clockwise = self.dragon(i).phases.holding_clockwise;
            // The game tests `aliveCrystals() >= 0` here: the outer ring in any fight.
            let outer = self.dragon_crystals(i).is_some();
            path = self.dragon_ring_path(i, &mut clockwise, outer);
            self.dragon_mut(i).phases.holding_clockwise = clockwise;
        }
        let t = self.dragon_next_node_target(i, &mut path);
        let ph = &mut self.dragon_mut(i).phases;
        if t.is_some() {
            ph.holding_target = t;
        }
        ph.holding_path = path;
    }

    /// `DragonStrafePlayerPhase.doServerTick`: flies at its target and spits a fireball once it
    /// has looked at it for five ticks.
    fn dragon_tick_strafe(&mut self, i: usize) {
        let attack = self.dragon(i).phases.strafe_attack.and_then(|u| self.index_of(u));
        let Some(t) = attack else {
            // "Skipping player strafe phase because no player was found".
            self.dragon_phase_to(i, DragonPhase::HoldingPattern);
            return;
        };
        if self.dragon(i).phases.strafe_path.as_ref().is_some_and(|p| p.is_done()) {
            let tp = self.entities[t].pos;
            let p = self.entities[i].pos;
            let (xd, zd) = (tp[0] - p[0], tp[2] - p[2]);
            let dist = (xd * xd + zd * zd).sqrt();
            let ho = (0.4f32 as f64 + dist / 80.0 - 1.0).min(10.0);
            self.dragon_mut(i).phases.strafe_target = Some([tp[0], tp[1] + ho, tp[2]]);
        }
        let target = self.dragon(i).phases.strafe_target;
        if self.dragon_needs_new_target(i, target, false) {
            // `findNewTarget`.
            let mut path = self.dragon_mut(i).phases.strafe_path.take();
            if path.as_ref().is_none_or(|p| p.is_done()) {
                let mut clockwise = self.dragon(i).phases.strafe_clockwise;
                let outer = self.dragon_crystals(i).unwrap_or(0) > 0;
                path = self.dragon_ring_path(i, &mut clockwise, outer);
                self.dragon_mut(i).phases.strafe_clockwise = clockwise;
            }
            let nt = self.dragon_next_node_target(i, &mut path);
            let ph = &mut self.dragon_mut(i).phases;
            if nt.is_some() {
                ph.strafe_target = nt;
            }
            ph.strafe_path = path;
        }
        if self.dist_sqr_between(t, i) < 4096.0 {
            if self.has_line_of_sight(i, t) {
                self.dragon_mut(i).phases.strafe_charge += 1;
                let (tp, p) = (self.entities[t].pos, self.entities[i].pos);
                let aim = normalize([tp[0] - p[0], 0.0, tp[2] - p[2]]);
                let r = self.living(i).y_rot * (std::f32::consts::PI / 180.0);
                let dir = normalize([sin(r as f64) as f64, 0.0, -cos(r as f64) as f64]);
                let d = dot(dir, aim) as f32;
                let mut angle = ((d as f64).acos() * 180.0f32 as f64 / std::f32::consts::PI as f64) as f32;
                angle += 0.5;
                if self.dragon(i).phases.strafe_charge >= 5 && (0.0..10.0).contains(&angle) {
                    let view = crate::shooter::view_vector(self.living(i).x_rot, self.living(i).y_rot);
                    let head = self.dragon(i).parts[HEAD].clone();
                    let sx = head.pos[0] - view[0];
                    let sy = head.y_at(0.5) + 0.5;
                    let sz = head.pos[2] - view[2];
                    let te = &self.entities[t];
                    let dir = [te.pos[0] - sx, te.pos[1] + te.size().1 as f64 * 0.5 - sy, te.pos[2] - sz];
                    // Level event 1017 draws nothing. `new DragonFireball(level, dragon,
                    // direction.normalize())` moves at its direction normalized again times 0.1,
                    // then is put at the start.
                    let n = normalize(normalize(dir));
                    let f = self.summon_dragon_fireball([sx, sy, sz], [n[0] * 0.1, n[1] * 0.1, n[2] * 0.1]);
                    // `new DragonFireball(level, dragon, direction)` owns it.
                    if let Some(k) = self.index_of(f) {
                        self.set_projectile_owner(k, Some(i));
                    }
                    let ph = &mut self.dragon_mut(i).phases;
                    ph.strafe_charge = 0;
                    if let Some(p) = ph.strafe_path.as_mut() {
                        while !p.is_done() {
                            p.advance();
                        }
                    }
                    self.dragon_phase_to(i, DragonPhase::HoldingPattern);
                }
            } else if self.dragon(i).phases.strafe_charge > 0 {
                self.dragon_mut(i).phases.strafe_charge -= 1;
            }
        } else if self.dragon(i).phases.strafe_charge > 0 {
            self.dragon_mut(i).phases.strafe_charge -= 1;
        }
    }

    /// `DragonLandingApproachPhase.doServerTick`: a path to the podium, then landing.
    fn dragon_tick_approach(&mut self, i: usize) {
        let target = self.dragon(i).phases.approach_target;
        if !self.dragon_needs_new_target(i, target, true) {
            return;
        }
        let mut path = self.dragon_mut(i).phases.approach_path.take();
        if path.as_ref().is_none_or(|p| p.is_done()) {
            let current = self.dragon_closest_node(i);
            let egg = self.dragon_egg(i, true);
            // `NEAR_EGG_TARGETING`: for combat, through walls.
            let t = Targeting::combat().ignore_line_of_sight();
            let player = self.nearest_player_targeted(&t, Some(i), [egg.x as f64, egg.y as f64, egg.z as f64]);
            let target = match player {
                Some(p) => {
                    let pp = self.entities[p].pos;
                    let aim = normalize([pp[0], 0.0, pp[2]]);
                    self.dragon_closest_node_at(i, -aim[0] * 40.0, 105.0, -aim[2] * 40.0)
                }
                None => self.dragon_closest_node_at(i, 40.0, egg.y as f64, 0.0),
            };
            path = self.dragon_find_path(i, current, target, Some(Node::new(egg.x, egg.y, egg.z)));
            if let Some(p) = path.as_mut() {
                p.advance();
            }
        }
        let t = self.dragon_next_node_target(i, &mut path);
        let done = path.as_ref().is_some_and(|p| p.is_done());
        let ph = &mut self.dragon_mut(i).phases;
        if t.is_some() {
            ph.approach_target = t;
        }
        ph.approach_path = path;
        if done {
            self.dragon_phase_to(i, DragonPhase::Landing);
        }
    }

    /// `DragonLandingPhase.doServerTick`: down onto the podium, then sitting.
    fn dragon_tick_landing(&mut self, i: usize) {
        if self.dragon(i).phases.landing_target.is_none() {
            let egg = self.dragon_egg(i, true);
            self.dragon_mut(i).phases.landing_target = Some([egg.x as f64 + 0.5, egg.y as f64, egg.z as f64 + 0.5]);
        }
        let t = self.dragon(i).phases.landing_target.expect("a target");
        if crate::mob::util::dist_sqr(t, self.entities[i].pos) < 1.0 {
            self.dragon_mut(i).phases.flame_count = 0;
            self.dragon_phase_to(i, DragonPhase::SittingScanning);
        }
    }

    /// `DragonTakeoffPhase.doServerTick`: a path away the way it looks, then holding once 10
    /// blocks from the podium.
    fn dragon_tick_takeoff(&mut self, i: usize) {
        let ph = &self.dragon(i).phases;
        if !ph.takeoff_first_tick && ph.takeoff_path.is_some() {
            let egg = self.dragon_egg(i, true);
            if dist_to_center_sqr(egg, self.entities[i].pos) >= 100.0 {
                self.dragon_phase_to(i, DragonPhase::HoldingPattern);
            }
            return;
        }
        self.dragon_mut(i).phases.takeoff_first_tick = false;
        // `findNewTarget`.
        let current = self.dragon_closest_node(i);
        let look = self.dragon_head_look(i);
        let target = self.dragon_closest_node_at(i, -look[0] * 40.0, 105.0, -look[2] * 40.0);
        let target = ring(target as i32, self.dragon_crystals(i).unwrap_or(0) > 0);
        let mut path = self.dragon_find_path(i, current, target, None);
        // `navigateToNextPathNode`, which advances once first.
        let mut next = None;
        if let Some(p) = path.as_mut() {
            p.advance();
            if !p.is_done() {
                let c = p.next_node_pos();
                p.advance();
                next = Some(c);
            }
        }
        if let Some(c) = next {
            let y = self.dragon_random_y(i, c.y);
            self.dragon_mut(i).phases.takeoff_target = Some([c.x as f64, y, c.z as f64]);
        }
        self.dragon_mut(i).phases.takeoff_path = path;
    }

    /// `DragonSittingFlamingPhase.doServerTick`: a cloud of dragon's breath under its head after
    /// ten ticks, for ten seconds.
    fn dragon_tick_flaming(&mut self, i: usize) {
        let ph = &mut self.dragon_mut(i).phases;
        ph.flame_ticks += 1;
        let (ticks, count) = (ph.flame_ticks, ph.flame_count);
        if ticks >= 200 {
            let next = if count >= 4 { DragonPhase::Takeoff } else { DragonPhase::SittingScanning };
            self.dragon_phase_to(i, next);
            return;
        }
        if ticks != 10 {
            return;
        }
        let head = self.dragon(i).parts[HEAD].clone();
        let p = self.entities[i].pos;
        let look = normalize([head.pos[0] - p[0], 0.0, head.pos[2] - p[2]]);
        let x = head.pos[0] + look[0] * 5.0 / 2.0;
        let z = head.pos[2] + look[2] * 5.0 / 2.0;
        let initial = head.y_at(0.5);
        let mut y = initial;
        let mut at = crate::path::containing(x, initial, z);
        while self.is_air(self.get(at)) {
            y -= 1.0;
            if y < 0.0 {
                y = initial;
                break;
            }
            at = crate::path::containing(x, y, z);
        }
        let y = y.floor() + 1.0;
        let cloud = Cloud {
            radius: 5.0,
            duration: 200,
            potion_duration_scale: 0.25,
            potion: Some("{custom_effects:[{id:\"minecraft:instant_damage\"}]}".into()),
            owner: Some(self.entities[i].uid),
            ..Cloud::default()
        };
        let uid = self.summon_area_effect_cloud([x, y, z], cloud);
        self.dragon_mut(i).phases.flame = Some(uid);
    }

    /// `DragonSittingScanningPhase.doServerTick`: turns toward a player near and level with it,
    /// then roars; with nobody for five seconds, takes off, charging a player within 150.
    fn dragon_tick_scanning(&mut self, i: usize) {
        self.dragon_mut(i).phases.scanning_time += 1;
        let time = self.dragon(i).phases.scanning_time;
        // `scanTargeting`: for combat, within 20, and at most 10 above or below.
        let mut t = Targeting::combat().range(20.0);
        t.selector = Some(|sim: &Sim, me: Option<usize>, target: usize| {
            me.is_none_or(|me| (sim.entities[target].pos[1] - sim.entities[me].pos[1]).abs() <= 10.0)
        });
        let p = self.entities[i].pos;
        if let Some(target) = self.nearest_player_targeted(&t, Some(i), p) {
            if time > 25 {
                self.dragon_phase_to(i, DragonPhase::SittingAttacking);
                return;
            }
            let tp = self.entities[target].pos;
            let aim = normalize([tp[0] - p[0], 0.0, tp[2] - p[2]]);
            let y_rot = self.living(i).y_rot;
            let r = y_rot * (std::f32::consts::PI / 180.0);
            let dir = normalize([sin(r as f64) as f64, 0.0, -cos(r as f64) as f64]);
            let d = dot(dir, aim) as f32;
            let angle = ((d as f64).acos() * 180.0f32 as f64 / std::f32::consts::PI as f64) as f32 + 0.5;
            if angle < 0.0 || angle > 10.0 {
                let head = self.dragon(i).parts[HEAD].pos;
                let (xa, za) = (tp[0] - head[0], tp[2] - head[2]);
                let delta = wrap_degrees_d(
                    180.0 - atan2(xa, za) * 180.0f32 as f64 / std::f32::consts::PI as f64 - y_rot as f64,
                )
                .clamp(-100.0, 100.0);
                let mut dist = (xa * xa + za * za).sqrt() as f32 + 1.0;
                let rot_speed = dist;
                if dist > 40.0 {
                    dist = 40.0;
                }
                let d = self.dragon_mut(i);
                d.y_rot_a *= 0.8;
                d.y_rot_a += delta as f32 * (0.7 / dist / rot_speed);
                let a = d.y_rot_a;
                self.living_mut(i).y_rot += a;
            }
        } else if time >= 100 {
            // `CHARGE_TARGETING`: for combat, within 150.
            let t = Targeting::combat().range(150.0);
            let target = self.nearest_player_targeted(&t, Some(i), p);
            self.dragon_phase_to(i, DragonPhase::Takeoff);
            if let Some(target) = target {
                self.dragon_phase_to(i, DragonPhase::ChargingPlayer);
                self.dragon_mut(i).phases.charge_target = Some(self.entities[target].pos);
            }
        }
    }

    /// `DragonChargePlayerPhase.doServerTick`.
    fn dragon_tick_charge(&mut self, i: usize) {
        let Some(target) = self.dragon(i).phases.charge_target else {
            // "Aborting charge player as no target was set."
            self.dragon_phase_to(i, DragonPhase::HoldingPattern);
            return;
        };
        // `timeSinceCharge > 0 && timeSinceCharge++ >= 10`: counted on once it has started.
        let time = self.dragon(i).phases.charge_time;
        if time > 0 {
            self.dragon_mut(i).phases.charge_time += 1;
            if time >= 10 {
                self.dragon_phase_to(i, DragonPhase::HoldingPattern);
                return;
            }
        }
        if self.dragon_needs_new_target(i, Some(target), true) {
            self.dragon_mut(i).phases.charge_time += 1;
        }
    }

    /// `DragonDeathPhase.doServerTick`: flies to the podium, dying once there (or stuck).
    fn dragon_tick_dying(&mut self, i: usize) {
        self.dragon_mut(i).phases.death_time += 1;
        if self.dragon(i).phases.death_target.is_none() {
            let egg = self.dragon_egg(i, false);
            self.dragon_mut(i).phases.death_target = Some([egg.x as f64 + 0.5, egg.y as f64, egg.z as f64 + 0.5]);
        }
        let t = self.dragon(i).phases.death_target;
        let health = if self.dragon_needs_new_target(i, t, true) { 0.0 } else { 1.0 };
        self.living_mut(i).set_health(health);
    }

    /// `EnderDragon.hurt(level, part, source, damage)`: the body takes a quarter (plus up to 1),
    /// and only players and the `always_hurts_ender_dragons` damage really hurt it.
    fn dragon_hurt_part(&mut self, i: usize, part: usize, src: &DamageSource, damage: f32) -> bool {
        let phase = self.dragon(i).phase;
        if phase == DragonPhase::Dying {
            return false;
        }
        let mut damage = damage;
        // `onHurt`: sitting, it takes nothing from arrows and what is thrown, which catch fire.
        if phase.is_sitting() && src.is("minecraft:cannot_hurt_perching_ender_dragon") {
            if let Some(d) = src.direct.and_then(|u| self.met(u)) {
                // `igniteForSeconds(1.0F)`.
                self.ignite(d, 20);
            }
            damage = 0.0;
        }
        if part != HEAD && part != NECK {
            damage = damage / 4.0 + damage.min(1.0);
        }
        if damage < 0.01 {
            return false;
        }
        let by_player = src.causing.and_then(|u| self.met(u)).is_some_and(|j| self.is_player(j));
        if by_player || src.is("minecraft:always_hurts_ender_dragons") {
            let before = self.living(i).health;
            // `reallyHurt`: `super.hurtServer`.
            if !self.living_invulnerable_to(i, src) {
                self.living_hurt_server(i, src, damage);
            }
            if self.index_of(self.entities[i].uid).is_some() && self.dragon(i).phase.is_sitting() {
                let after = self.living(i).health;
                let max = self.living(i).max_health();
                let d = self.dragon_mut(i);
                d.sitting_damage = d.sitting_damage + before - after;
                if d.sitting_damage > 0.25 * max {
                    d.sitting_damage = 0.0;
                    self.dragon_phase_to(i, DragonPhase::Takeoff);
                }
            }
        }
        true
    }

    /// `checkCrystals`: healed a point every ten ticks by its crystal, and now and then the
    /// nearest crystal within 32 blocks becomes its crystal.
    fn dragon_check_crystals(&mut self, i: usize) {
        if let Some(c) = self.dragon(i).nearest_crystal {
            if self.index_of(c).is_none_or(|j| !self.entities[j].alive) {
                self.dragon_mut(i).nearest_crystal = None;
            } else if self.entities[i].ticks.is_multiple_of(10) {
                let l = self.living_mut(i);
                if l.health < l.max_health() {
                    let h = l.health + 1.0;
                    l.set_health(h);
                }
            }
        }
        // RANDOM: `this.random.nextInt(10) == 0`.
        if self.entities[i].random.next_int(10) == 0 {
            let area = inflate(&self.entities[i].aabb(), 32.0, 32.0, 32.0);
            let crystals = self.entities_in(&area, |e| matches!(e.kind, EntityKind::EndCrystal { .. }));
            let mut nearest = None;
            let mut best = f64::MAX;
            for c in crystals {
                let d = self.dist_sqr_between(c, i);
                if d < best {
                    best = d;
                    nearest = Some(self.entities[c].uid);
                }
            }
            self.dragon_mut(i).nearest_crystal = nearest;
        }
    }

    /// `EnderDragon.knockBack`: living entities under a wing are thrown off, and hurt for 5
    /// unless it sits or they were hurt by a mob in the last two ticks.
    fn dragon_knock_back(&mut self, i: usize, area: Aabb) {
        let body = self.dragon(i).parts[BODY].aabb();
        let (xm, zm) = ((body[0] + body[3]) / 2.0, (body[2] + body[5]) / 2.0);
        let uids = self.dragon_victims(i, area);
        let me = self.entities[i].uid;
        for u in uids {
            let Some(j) = self.index_of(u) else { continue };
            if !self.is_living(j) {
                continue;
            }
            let p = self.entities[j].pos;
            let (xd, zd) = (p[0] - xm, p[2] - zm);
            let dd = (xd * xd + zd * zd).max(0.1);
            self.entity_push_by(j, [xd / dd * 4.0, 0.2f32 as f64, zd / dd * 4.0]);
            let recent = self.living(j).last_hurt_by_mob_time as i64 >= self.entities[j].ticks as i64 - 2;
            if !self.dragon(i).phase.is_sitting() && !recent && self.teams_allow_damage(i, j) {
                let src = DamageSource { kind: "minecraft:mob_attack", direct: Some(me), causing: Some(me), at: None };
                self.living_hurt(j, &src, 5.0);
                self.ench_post_attack_effects(j, &src);
            }
        }
    }

    /// `EnderDragon.hurt(level, entities)`: living entities at its head or neck take 10.
    fn dragon_bite(&mut self, i: usize, area: Aabb) {
        let me = self.entities[i].uid;
        for u in self.dragon_victims(i, area) {
            let Some(j) = self.index_of(u) else { continue };
            if self.is_living(j) && self.teams_allow_damage(i, j) {
                let src = DamageSource { kind: "minecraft:mob_attack", direct: Some(me), causing: Some(me), at: None };
                self.living_hurt(j, &src, 10.0);
                self.ench_post_attack_effects(j, &src);
            }
        }
    }

    /// `getEntities(this, area, NO_CREATIVE_OR_SPECTATOR)`, by id.
    fn dragon_victims(&self, i: usize, area: Aabb) -> Vec<u64> {
        let me = self.entities[i].uid;
        let found = self.entities_in(&area, |e| e.uid != me);
        found
            .into_iter()
            .filter(|&j| !(self.is_player(j) && (self.is_spectator(j) || self.is_creative(j))))
            .map(|j| self.entities[j].uid)
            .collect()
    }

    /// `checkWalls`: breaks what it flies through, unless it is immune or griefing is off, when
    /// it is in a wall.
    fn dragon_check_walls(&mut self, i: usize, b: Aabb) -> bool {
        let (x0, y0, z0) = (b[0].floor() as i32, b[1].floor() as i32, b[2].floor() as i32);
        let (x1, y1, z1) = (b[3].floor() as i32, b[4].floor() as i32, b[5].floor() as i32);
        let mut hit_wall = false;
        let mut destroyed = false;
        let griefing = self.rule_on("mob_griefing", true);
        for x in x0..=x1 {
            for y in y0..=y1 {
                for z in z0..=z1 {
                    let p = Pos::new(x, y, z);
                    let s = self.get(p);
                    let info = self.p.info(s);
                    if !self.is_air(s) && !info.has_tag("minecraft:dragon_transparent") {
                        if griefing && !info.has_tag("minecraft:dragon_immune") {
                            destroyed = self.remove_block(p, false) || destroyed;
                        } else {
                            hit_wall = true;
                        }
                    }
                }
            }
        }
        if destroyed {
            let r = &mut self.entities[i].random;
            // RANDOM: `x0 + random.nextInt(x1 - x0 + 1)`, then y, then z, for level event 2008,
            // which draws nothing more.
            r.next_int(x1 - x0 + 1);
            r.next_int(y1 - y0 + 1);
            r.next_int(z1 - z0 + 1);
        }
        hit_wall
    }

    /// `tickPart`.
    fn dragon_tick_part(&mut self, i: usize, k: usize, x: f64, y: f64, z: f64) {
        let p = self.entities[i].pos;
        self.dragon_mut(i).parts[k].pos = [p[0] + x, p[1] + y, p[2] + z];
    }

    /// `EnderDragon.aiStep`, which runs in place of `LivingEntity.aiStep`.
    fn dragon_ai_step(&mut self, i: usize) {
        // `processFlappingMovement`.
        let d = self.dragon(i);
        let tau = std::f32::consts::PI * 2.0;
        let flap = cos((d.flap_time * tau) as f64);
        let old_flap = cos((d.o_flap_time * tau) as f64);
        if old_flap <= -0.3 && flap >= -0.3 {
            // `onFlap` makes a sound only on clients.
            let uid = self.entities[i].uid;
            let at = self.entities[i].pos;
            self.game_event(GameEvent::Flap, at, Context::of(Some(Source::Entity(uid)), None));
        }
        let d = self.dragon_mut(i);
        d.o_flap_time = d.flap_time;
        // `maybeOurFight`.
        let uid = self.entities[i].uid;
        if self.dragon_fight().is_some_and(|f| f.dragon == Some(uid)) {
            self.dragon_mut(i).in_fight = true;
        }
        if self.living(i).dead_or_dying() {
            let r = &mut self.entities[i].random;
            // RANDOM: the explosion particle's three `(this.random.nextFloat() - 0.5F) * n`,
            // drawn on the server too.
            r.next_float();
            r.next_float();
            r.next_float();
            return;
        }
        self.dragon_check_crystals(i);
        let v = self.entities[i].vel;
        let mut flap_speed = 0.2 / (((v[0] * v[0] + v[2] * v[2]).sqrt() as f32) * 10.0 + 1.0);
        flap_speed *= 2.0f64.powf(v[1]) as f32;
        let sitting = self.dragon(i).phase.is_sitting();
        let in_wall = self.dragon(i).in_wall;
        let d = self.dragon_mut(i);
        if sitting {
            d.flap_time += 0.1;
        } else if in_wall {
            d.flap_time += flap_speed * 0.5;
        } else {
            d.flap_time += flap_speed;
        }
        let l = self.living_mut(i);
        l.y_rot = wrap_degrees(l.y_rot);
        if self.mob(i).no_ai {
            self.dragon_mut(i).flap_time = 0.5;
            return;
        }
        let (y, y_rot) = (self.entities[i].pos[1], self.living(i).y_rot);
        self.dragon_mut(i).record(y, y_rot);
        let before = self.dragon(i).phase;
        self.dragon_phase_tick(i);
        if self.index_of(self.entities[i].uid).is_none() || !self.is_living(i) {
            return;
        }
        if self.dragon(i).phase != before {
            self.dragon_phase_tick(i);
        }
        if let Some(t) = self.dragon_target_of(i) {
            self.dragon_fly_toward(i, t);
        }
        self.apply_block_effects(i);
        let y_rot = self.living(i).y_rot;
        self.living_mut(i).y_body_rot = y_rot;
        self.dragon_update_parts(i);
    }

    /// The steering of `aiStep` toward the phase's target.
    fn dragon_fly_toward(&mut self, i: usize, t: [f64; 3]) {
        let p = self.entities[i].pos;
        let (xdd, mut ydd, zdd) = (t[0] - p[0], t[1] - p[1], t[2] - p[2]);
        let dist = xdd * xdd + ydd * ydd + zdd * zdd;
        let max = self.dragon(i).phase.fly_speed();
        let horizontal = (xdd * xdd + zdd * zdd).sqrt();
        if horizontal > 0.0 {
            ydd = (ydd / horizontal).clamp(-max as f64, max as f64);
        }
        self.entities[i].vel[1] += ydd * 0.1;
        let l = self.living_mut(i);
        l.y_rot = wrap_degrees(l.y_rot);
        let aim = normalize([t[0] - p[0], t[1] - p[1], t[2] - p[2]]);
        let r = self.living(i).y_rot * (std::f32::consts::PI / 180.0);
        let dir = normalize([sin(r as f64) as f64, self.entities[i].vel[1], -cos(r as f64) as f64]);
        let dotp = ((dot(dir, aim) as f32 + 0.5) / 1.5).max(0.0);
        if xdd.abs() > 1.0e-5f32 as f64 || zdd.abs() > 1.0e-5f32 as f64 {
            let y_rot = self.living(i).y_rot;
            let y_rot_d = wrap_degrees(180.0 - atan2(xdd, zdd) as f32 * (180.0f32 / std::f32::consts::PI) - y_rot)
                .clamp(-50.0, 50.0);
            let turn = self.dragon_turn_speed(i);
            let d = self.dragon_mut(i);
            d.y_rot_a *= 0.8;
            d.y_rot_a += y_rot_d * turn;
            let a = d.y_rot_a;
            self.living_mut(i).y_rot += a * 0.1;
        }
        let span = (2.0 / (dist + 1.0)) as f32;
        self.move_relative(i, 0.06 * (dotp * span + (1.0 - span)), [0.0, 0.0, -1.0]);
        let v = self.entities[i].vel;
        if self.dragon(i).in_wall {
            let k = 0.8f32 as f64;
            self.entity_move(i, [v[0] * k, v[1] * k, v[2] * k]);
        } else {
            self.entity_move(i, v);
        }
        let v = self.entities[i].vel;
        let actual = normalize(v);
        let slide = 0.8 + 0.15 * (dot(actual, dir) + 1.0) / 2.0;
        self.entities[i].vel = [v[0] * slide, v[1] * 0.91f32 as f64, v[2] * slide];
    }

    /// The parts' half of `aiStep`: each part moved round the dragon, the wings knocking back
    /// and the head and neck biting what they meet, then the walls.
    fn dragon_update_parts(&mut self, i: usize) {
        let old: Vec<[f64; 3]> = self.dragon(i).parts.iter().map(|p| p.pos).collect();
        let d = self.dragon(i);
        let (h5, h10, h0) = (d.sample(5), d.sample(10), d.sample(0));
        let rad = std::f32::consts::PI / 180.0;
        let tilt = (h5.0 - h10.0) as f32 * 10.0 * rad;
        let (cc_tilt, ss_tilt) = (cos(tilt as f64), sin(tilt as f64));
        let y_rot = self.living(i).y_rot;
        let rot1 = y_rot * rad;
        let (ss1, cc1) = (sin(rot1 as f64), cos(rot1 as f64));
        self.dragon_tick_part(i, BODY, (ss1 * 0.5) as f64, 0.0, (-cc1 * 0.5) as f64);
        self.dragon_tick_part(i, WING1, (cc1 * 4.5) as f64, 2.0, (ss1 * 4.5) as f64);
        self.dragon_tick_part(i, WING2, (cc1 * -4.5) as f64, 2.0, (ss1 * -4.5) as f64);
        if self.living(i).hurt_time <= 0 {
            for w in [WING1, WING2] {
                let b = inflate(&self.dragon(i).parts[w].aabb(), 4.0, 2.0, 4.0);
                let b = [b[0], b[1] - 2.0, b[2], b[3], b[4] - 2.0, b[5]];
                self.dragon_knock_back(i, b);
            }
            for k in [HEAD, NECK] {
                let b = inflate(&self.dragon(i).parts[k].aabb(), 1.0, 1.0, 1.0);
                self.dragon_bite(i, b);
            }
            if self.index_of(self.entities[i].uid).is_none() || !self.is_living(i) {
                return;
            }
        }
        let y_rot = self.living(i).y_rot;
        let y_rot_a = self.dragon(i).y_rot_a;
        let a2 = y_rot * rad - y_rot_a * 0.01;
        let (ss2, cc2) = (sin(a2 as f64), cos(a2 as f64));
        let y_offset = if self.dragon(i).phase.is_sitting() { -1.0f32 } else { (h5.0 - h0.0) as f32 };
        self.dragon_tick_part(
            i,
            HEAD,
            (ss2 * 6.5 * cc_tilt) as f64,
            (y_offset + ss_tilt * 6.5) as f64,
            (-cc2 * 6.5 * cc_tilt) as f64,
        );
        self.dragon_tick_part(
            i,
            NECK,
            (ss2 * 5.5 * cc_tilt) as f64,
            (y_offset + ss_tilt * 5.5) as f64,
            (-cc2 * 5.5 * cc_tilt) as f64,
        );
        let p1 = self.dragon(i).sample(5);
        for k in 0..3 {
            let p0 = self.dragon(i).sample(12 + k * 2);
            let rot = y_rot * rad + wrap_degrees(p0.1 - p1.1) * rad;
            let (ss, cc) = (sin(rot as f64), cos(rot as f64));
            let dd = (k + 1) as f32 * 2.0;
            self.dragon_tick_part(
                i,
                TAIL1 + k as usize,
                (-(ss1 * 1.5 + ss * dd) * cc_tilt) as f64,
                p0.0 - p1.0 - ((dd + 1.5) * ss_tilt) as f64 + 1.5,
                ((cc1 * 1.5 + cc * dd) * cc_tilt) as f64,
            );
        }
        let boxes = [HEAD, NECK, BODY].map(|k| self.dragon(i).parts[k].aabb());
        let mut in_wall = self.dragon_check_walls(i, boxes[0]);
        in_wall |= self.dragon_check_walls(i, boxes[1]);
        in_wall |= self.dragon_check_walls(i, boxes[2]);
        let d = self.dragon_mut(i);
        d.in_wall = in_wall;
        if d.in_fight {
            self.dragon_fight_saw(self.entities[i].uid);
        }
        let d = self.dragon_mut(i);
        for (part, o) in d.parts.iter_mut().zip(old) {
            part.old = o;
        }
    }

    /// `EnderDragon.kill`: gone at once, and dead to its fight.
    pub(crate) fn dragon_kill(&mut self, i: usize) {
        let (uid, at) = (self.entities[i].uid, self.entities[i].pos);
        let in_fight = self.dragon(i).in_fight;
        self.remove_entity(i);
        self.game_event(GameEvent::EntityDie, at, Context::of(Some(Source::Entity(uid)), None));
        if in_fight {
            self.dragon_fight_saw(uid);
            self.dragon_fight_killed(uid);
        }
    }

    /// `EnderDragon.tickDeath`: rises for ten seconds, giving out experience from 7.5 seconds,
    /// then is gone.
    fn dragon_tick_death(&mut self, i: usize) {
        if self.dragon(i).in_fight {
            self.dragon_fight_saw(self.entities[i].uid);
        }
        let d = self.dragon_mut(i);
        d.death_time += 1;
        let t = d.death_time;
        if (180..=200).contains(&t) {
            let r = &mut self.entities[i].random;
            // RANDOM: the explosion emitter's three `(this.random.nextFloat() - 0.5F) * n`, drawn
            // on the server too.
            r.next_float();
            r.next_float();
            r.next_float();
        }
        // The first kill of the fight gives more.
        let first = self.dragon(i).in_fight && self.dragon_fight().is_some_and(|f| !f.previously_killed);
        let xp = if first { 12000 } else { 500 };
        let drops = self.rule_on("mob_drops", true);
        if t > 150 && t % 5 == 0 && drops {
            let at = self.entities[i].pos;
            self.award_experience(at, (xp as f32 * 0.08).floor() as i32);
        }
        // Global level event 1028 draws nothing.
        self.entity_move(i, [0.0, 0.1f32 as f64, 0.0]);
        for part in self.dragon_mut(i).parts.iter_mut() {
            part.old = part.pos;
            part.pos[1] += 0.1f32 as f64;
        }
        if t >= 200 {
            if drops {
                let at = self.entities[i].pos;
                self.award_experience(at, (xp as f32 * 0.2).floor() as i32);
            }
            let uid = self.entities[i].uid;
            let at = self.entities[i].pos;
            if self.dragon(i).in_fight {
                self.dragon_fight_killed(uid);
            }
            self.remove_entity(i);
            self.game_event(GameEvent::EntityDie, at, Context::of(Some(Source::Entity(uid)), None));
        }
    }
}

/// `reconstructPath`: back from `to` (then `last` after it) to the start.
fn dragon_reconstruct(nodes: &[Node], to: usize, last: Option<Node>) -> Path {
    let mut list = Vec::new();
    let mut k = Some(to);
    while let Some(n) = k {
        list.push(nodes[n]);
        k = nodes[n].came_from;
    }
    list.reverse();
    if let Some(l) = last {
        list.push(l);
    }
    let end = *list.last().expect("a node");
    for n in list.iter_mut() {
        n.came_from = None;
    }
    Path::new(list, Pos::new(end.x, end.y, end.z), true)
}

impl MobKind for EnderDragon {
    /// `EnderDragon.canRide`: never.
    fn can_ride(&self) -> bool {
        false
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(DragonExt {
            parts: Vec::new(),
            flap_time: 0.0,
            o_flap_time: 0.0,
            in_wall: false,
            death_time: 0,
            y_rot_a: 0.0,
            nearest_crystal: None,
            fight_origin: Pos::new(0, 0, 0),
            in_fight: false,
            sitting_damage: 0.0,
            nodes: None,
            history: vec![(0.0, 0.0); 64],
            history_head: -1,
            // The phase manager's constructor: `setPhase(HOVERING)`, whose `begin` clears the
            // target.
            phase: DragonPhase::Hover,
            phases: Phases::default(),
            struck: None,
        }))
    }

    /// The constructor: eight parts, each an entity with its own id (and random), at the
    /// origin; and no physics.
    fn construct(&self, sim: &mut Sim, i: usize) {
        let mut parts = Vec::with_capacity(8);
        for (name, width, height) in PARTS {
            let id = sim.new_entity_id();
            let _ = sim.new_entity_random();
            parts.push(Part { name, width, height, id, pos: [0.0; 3], old: [0.0; 3] });
        }
        sim.dragon_mut(i).parts = parts;
        sim.entities[i].no_physics = true;
    }

    fn ai_step(&self, sim: &mut Sim, i: usize) -> bool {
        sim.dragon_ai_step(i);
        true
    }

    fn tick_death(&self, sim: &mut Sim, i: usize) -> bool {
        sim.dragon_tick_death(i);
        true
    }

    /// `EnderDragon.handleKillingBlow`: unless sitting, it lives on at 1 health to fly to its
    /// podium and die there.
    fn handle_killing_blow(&self, sim: &mut Sim, i: usize) {
        if !sim.dragon(i).phase.is_sitting() {
            sim.living_mut(i).set_health(1.0);
            sim.dragon_phase_to(i, DragonPhase::Dying);
        }
    }

    /// `EnderDragon.hurtServer`: as the body, or `EnderDragonPart.hurtServer` of the part struck,
    /// which fire does not hurt (`isInvulnerableToBase`).
    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        let struck = sim.dragon(i).struck;
        if struck.is_some() && src.is("minecraft:is_fire") {
            return false;
        }
        sim.dragon_hurt_part(i, struck.unwrap_or(BODY), src, amount)
    }

    /// `EnderDragon.checkDespawn` does nothing.
    fn check_despawn(&self, _sim: &mut Sim, _i: usize) -> bool {
        true
    }

    /// `EnderDragon.sanitizeScale`: always 1.
    fn sanitize_scale(&self, _scale: f32) -> f32 {
        1.0
    }

    fn takes_knockback(&self, sim: &Sim, i: usize) -> bool {
        !sim.dragon(i).phase.is_sitting()
    }

    fn accepts_effects(&self) -> bool {
        false
    }

    /// `EnderDragon.isPickable`: only its parts are.
    fn is_pickable(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// `EnderDragon.canAttack`: `target.canBeSeenAsEnemy()`, which the plain check ends with;
    /// it also attacks players in peaceful, which the plain check refuses.
    fn can_attack(&self, _sim: &Sim, _i: usize, _target: usize) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `EnderDragon.aiStep`: it climbs by a tenth of the slope to its target, which `flySpeed`
    /// limits.
    #[test]
    fn a_dragon_climbs_by_a_tenth_of_the_slope() {
        for (up, slope) in [(5.0, 0.25), (100.0, 0.6f32 as f64)] {
            let mut sim = super::super::test_sim();
            let uid = sim.summon_mob("minecraft:ender_dragon", [0.0, 100.0, 0.0], &Default::default()).unwrap();
            sim.dragon_set_phase(uid, DragonPhase::HoldingPattern);
            let i = sim.index_of(uid).unwrap();
            sim.entities[i].vel = [0.0; 3];
            sim.dragon_fly_toward(i, [0.0, 100.0 + up, 20.0]);
            assert!((sim.entities[i].pos[1] - (100.0 + slope * 0.1)).abs() < 1e-9, "{}", sim.entities[i].pos[1]);
        }
    }
}

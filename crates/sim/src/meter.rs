//! Counts of the work a world gives the server, by what does it, where and when.
//!
//! [`Sim::measure`] starts counting and [`Sim::take_counts`] hands over what the ticks since then
//! did. The counts are of calls the game makes too (each [`Work`] names the method), so they
//! compare designs whatever machine runs them; they are not times. Nothing here feeds back into
//! the world: the light work is counted on a light engine of the meter's own. While nothing is
//! measured, all that is left is a test of an empty option.
//!
//! What a mod such as Lithium or Moonrise saves is not taken off: a hopper that Lithium puts to
//! sleep still counts as ticking here.

use crate::light::Light;
use crate::world::{Blocks, Fx, FxMap};
use crate::{EntityKind, Phase, Sim};
use rdk_core::data::StateId;
use rdk_core::{Area, Pos};
use serde::Serialize;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::hash::BuildHasherDefault;

/// A kind of work.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Work {
    /// `NeighborUpdater.executeUpdate`, by the block that hears it.
    NeighborUpdate,
    /// `NeighborUpdater.executeShapeUpdate`, by the block that hears it.
    ShapeUpdate,
    /// A scheduled block tick that ran (`ServerLevel.tickBlock`).
    BlockTick,
    /// A scheduled fluid tick that ran (`ServerLevel.tickFluid`).
    FluidTick,
    /// `BlockState.randomTick`.
    RandomTick,
    /// A block event that ran (`ServerLevel.doBlockEvent`).
    BlockEvent,
    /// A block state stored (`LevelChunk.setBlockState`), by the block that was there, or the new
    /// one where there was air.
    BlockChange,
    /// A change that makes the light engines look again (`LightEngine.checkBlock`), by the block as
    /// in [`Work::BlockChange`]. The game does light work on a thread of its own.
    LightCheck,
    /// An entry the light engines took off their queues to spread or take back light. A tick's
    /// changes are lit together, so it belongs to no block and no place.
    LightStep,
    /// `TickingBlockEntity.tick`.
    BlockEntityTick,
    /// A hopper's tick that only counted down its cooldown.
    HopperCooling,
    /// A hopper's tick stopped by redstone.
    HopperLocked,
    /// A hopper's tick that moved an item out, in, or both.
    HopperMoved,
    /// A hopper's tick that looked for something to move and moved nothing.
    HopperIdle,
    /// A hopper that looked through the slots of the container above it.
    HopperPull,
    /// A hopper or hopper minecart that looked for items lying around it (`getItemsAtAndAbove`).
    HopperSearch,
    /// A look for a container minecart or boat where no container block is
    /// (`HopperBlockEntity.getEntityContainer`).
    ContainerSearch,
    /// An item entity in a hopper's bowl that made it move something, between the hopper's own ticks
    /// (`entityInside`).
    HopperTouched,
    /// An entity's tick, passengers included.
    EntityTick,
    /// `Entity.move`.
    EntityMove,
    /// `Entity.collide`: the blocks and entities around a movement gathered and tested.
    EntityCollide,
    /// `Entity.push(Entity)`: one entity shoving another, by the one that shoves.
    EntityPush,
    /// `PathFinder.findPath`, by the entity that searches.
    PathSearch,
    /// A node a path search took off its open set.
    PathNode,
    /// A block whose new state goes to each player watching: once for each time the game sends
    /// its changes, however often it changed in between.
    BlockSent,
    /// A block change packet to each player watching: one for each chunk section with changes.
    BlockPacket,
    /// `ClientboundBlockEventPacket` to each player within 64 blocks.
    EventPacket,
    /// A movement or speed packet to each player watching the entity. An estimate from
    /// `ServerEntity.sendChanges`: turning, entity data and syncs asked for early are left out,
    /// and each entity's interval counts from when the meter first saw it.
    EntityPacket,
}

impl Work {
    pub const ALL: [Work; 28] = [
        Work::NeighborUpdate,
        Work::ShapeUpdate,
        Work::BlockTick,
        Work::FluidTick,
        Work::RandomTick,
        Work::BlockEvent,
        Work::BlockChange,
        Work::LightCheck,
        Work::LightStep,
        Work::BlockEntityTick,
        Work::HopperCooling,
        Work::HopperLocked,
        Work::HopperMoved,
        Work::HopperIdle,
        Work::HopperPull,
        Work::HopperSearch,
        Work::ContainerSearch,
        Work::HopperTouched,
        Work::EntityTick,
        Work::EntityMove,
        Work::EntityCollide,
        Work::EntityPush,
        Work::PathSearch,
        Work::PathNode,
        Work::BlockSent,
        Work::BlockPacket,
        Work::EventPacket,
        Work::EntityPacket,
    ];

    /// The name it is reported by.
    pub fn name(self) -> &'static str {
        match self {
            Work::NeighborUpdate => "neighbor_update",
            Work::ShapeUpdate => "shape_update",
            Work::BlockTick => "block_tick",
            Work::FluidTick => "fluid_tick",
            Work::RandomTick => "random_tick",
            Work::BlockEvent => "block_event",
            Work::BlockChange => "block_change",
            Work::LightCheck => "light_check",
            Work::LightStep => "light_step",
            Work::BlockEntityTick => "block_entity_tick",
            Work::HopperCooling => "hopper_cooling",
            Work::HopperLocked => "hopper_locked",
            Work::HopperMoved => "hopper_moved",
            Work::HopperIdle => "hopper_idle",
            Work::HopperPull => "hopper_pull",
            Work::HopperSearch => "hopper_search",
            Work::ContainerSearch => "container_search",
            Work::HopperTouched => "hopper_touched",
            Work::EntityTick => "entity_tick",
            Work::EntityMove => "entity_move",
            Work::EntityCollide => "entity_collide",
            Work::EntityPush => "entity_push",
            Work::PathSearch => "path_search",
            Work::PathNode => "path_node",
            Work::BlockSent => "block_sent",
            Work::BlockPacket => "block_packet",
            Work::EventPacket => "event_packet",
            Work::EntityPacket => "entity_packet",
        }
    }

    /// Whether a tick with this work in it is one where the machine does something: a block
    /// changes or an item moves.
    fn is_action(self) -> bool {
        matches!(self, Work::BlockChange | Work::BlockEvent | Work::HopperMoved | Work::HopperTouched)
    }
}

/// How often each [`Work`] was done, by [`Work::ALL`]'s order.
pub type Totals = [u64; Work::ALL.len()];

/// What one game tick did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TickWork {
    /// The tick, as [`Change::tick`](crate::Change::tick) counts.
    pub tick: u64,
    /// Whether a block changed or a hopper moved an item in it.
    pub active: bool,
    pub totals: Totals,
}

/// How often one block or entity type did one thing at one place.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Row {
    pub work: Work,
    /// A block or entity type, without `minecraft:`; empty where the work belongs to neither.
    pub what: String,
    /// Where it was; `None` where the work belongs to no place.
    pub pos: Option<Pos>,
    /// How often in the ticks where the machine waited, and in those where it did something.
    pub idle: u64,
    pub active: u64,
}

/// The work of the ticks measured.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub ticks: Vec<TickWork>,
    /// By work, then name, then place.
    pub rows: Vec<Row>,
}

impl Counts {
    /// The ticks counted in which the machine waited, or did something.
    pub fn ticks_when(&self, active: bool) -> u64 {
        self.ticks.iter().filter(|t| t.active == active).count() as u64
    }

    /// How often `work` was done in all.
    pub fn total(&self, work: Work) -> u64 {
        self.ticks.iter().map(|t| t.totals[work as usize]).sum()
    }

    /// How often `work` was done while the machine waited, or did something.
    pub fn total_when(&self, work: Work, active: bool) -> u64 {
        self.ticks.iter().filter(|t| t.active == active).map(|t| t.totals[work as usize]).sum()
    }

    /// The most `work` one tick did, and that tick.
    pub fn peak(&self, work: Work) -> Option<(u64, u64)> {
        let most = self.ticks.iter().map(|t| t.totals[work as usize]).max()?;
        let at = self.ticks.iter().find(|t| t.totals[work as usize] == most)?;
        Some((most, at.tick))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Subject {
    None,
    Block(u32),
    /// An index into [`Meter::names`].
    Entity(u32),
}

/// What `ServerEntity` remembers of an entity to decide what to send.
#[derive(Clone)]
struct Sent {
    count: i32,
    pos: [f64; 3],
    vel: [f64; 3],
    delay: i32,
    riding: bool,
    on_ground: bool,
}

#[derive(Clone)]
pub(crate) struct Meter {
    /// Only work done in here counts; everywhere when `None`.
    area: Option<Area>,
    /// The work of the tick under way.
    now: FxMap<(Work, Subject, Option<Pos>), u64>,
    /// The work of the ticks done, while waiting and while doing something.
    done: FxMap<(Work, Subject, Option<Pos>), [u64; 2]>,
    ticks: Vec<TickWork>,
    names: Vec<String>,
    ids: std::collections::HashMap<String, u32>,
    /// What is ticking, for the work it does further down.
    who: Option<(Subject, Pos)>,
    light: Light,
    /// The changes the light engine has yet to see.
    changed: Vec<(Pos, StateId, StateId)>,
    /// The blocks to send, as `ChunkHolder.changedBlocksPerSection`.
    send: HashSet<Pos, BuildHasherDefault<Fx>>,
    sent: FxMap<u64, Sent>,
}

impl Meter {
    fn add(&mut self, work: Work, what: Subject, pos: Pos, n: u64) {
        if n > 0 && self.area.is_none_or(|a| a.contains(pos)) {
            *self.now.entry((work, what, Some(pos))).or_insert(0) += n;
        }
    }

    fn name(&mut self, id: &str) -> u32 {
        if let Some(&n) = self.ids.get(id) {
            return n;
        }
        let n = self.names.len() as u32;
        self.names.push(id.trim_start_matches("minecraft:").to_string());
        self.ids.insert(id.to_string(), n);
        n
    }

    /// Lights what the tick changed.
    fn run_light(&mut self, w: &Blocks) {
        let changes = std::mem::take(&mut self.changed);
        let steps = self.light.apply(changes, w);
        if steps > 0 {
            *self.now.entry((Work::LightStep, Subject::None, None)).or_insert(0) += steps;
        }
    }

    fn end_tick(&mut self, tick: u64) {
        let mut totals: Totals = [0; Work::ALL.len()];
        for (&(work, ..), &n) in &self.now {
            totals[work as usize] += n;
        }
        let active = Work::ALL.iter().any(|w| w.is_action() && totals[*w as usize] > 0);
        for (k, n) in self.now.drain() {
            self.done.entry(k).or_insert([0; 2])[active as usize] += n;
        }
        self.ticks.push(TickWork { tick, active, totals });
        self.who = None;
    }
}

/// `EntityType.updateInterval`, `None` for a type with `noUpdateInterval`, from `EntityTypes`.
fn update_interval(id: &str) -> Option<i32> {
    Some(match id.trim_start_matches("minecraft:") {
        "area_effect_cloud" | "cushion" | "end_crystal" | "glow_item_frame" | "item_frame" | "leash_knot"
        | "lightning_bolt" | "painting" => return None,
        "block_display" | "item_display" | "text_display" => 1,
        "allay" | "mannequin" | "evoker_fangs" | "player" => 2,
        "eye_of_ender" => 4,
        "fishing_bobber" => 5,
        "breeze_wind_charge" | "dragon_fireball" | "egg" | "ender_pearl" | "experience_bottle" | "fireball"
        | "firework_rocket" | "splash_potion" | "lingering_potion" | "small_fireball" | "snowball" | "tnt"
        | "wind_charge" | "wither_skull" | "llama_spit" => 10,
        "arrow" | "experience_orb" | "falling_block" | "item" | "spectral_arrow" | "trident" => 20,
        _ => 3,
    })
}

/// `EntityType.trackDeltas`: false for a type with `dontTrackDeltas`.
fn tracks_deltas(id: &str) -> bool {
    !matches!(
        id.trim_start_matches("minecraft:"),
        "bat"
            | "cushion"
            | "end_crystal"
            | "evoker_fangs"
            | "glow_item_frame"
            | "item_frame"
            | "leash_knot"
            | "llama_spit"
            | "painting"
            | "wither"
            | "player"
    )
}

fn dist_sqr(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|k| (a[k] - b[k]) * (a[k] - b[k])).sum()
}

impl Sim {
    /// Starts counting the work done in `area`, or everywhere, dropping what was counted before.
    /// An entity counts where it stands, and a block's change where the block is. What a player's
    /// action does between two ticks counts in the tick after it.
    pub fn measure(&mut self, area: Option<Area>) {
        let mut light = Light::new(&self.p.data, self.p.t.air, self.rules.dimension.kind().has_skylight);
        light.apply(Light::whole(&self.world, self.p.t.air), &self.world);
        self.meter = Some(Box::new(RefCell::new(Meter {
            area,
            now: FxMap::default(),
            done: FxMap::default(),
            ticks: Vec::new(),
            names: Vec::new(),
            ids: Default::default(),
            who: None,
            light,
            changed: Vec::new(),
            send: HashSet::default(),
            sent: FxMap::default(),
        })));
    }

    /// Stops counting.
    pub fn stop_measuring(&mut self) {
        self.meter = None;
    }

    /// What the ticks since [`Sim::measure`] or the last call did; empty when nothing is measured.
    pub fn take_counts(&mut self) -> Counts {
        let Some(m) = self.meter.as_mut() else { return Counts::default() };
        let m = m.get_mut();
        // Two states of one name share a block, but two entity ids may share a name only through
        // the namespace, so rows are joined by name.
        let mut rows: BTreeMap<(Work, String, Option<(i32, i32, i32)>), [u64; 2]> = BTreeMap::new();
        for ((work, what, pos), n) in m.done.drain() {
            let name = match what {
                Subject::None => String::new(),
                Subject::Block(b) => self.p.data.blocks[b as usize].id.trim_start_matches("minecraft:").to_string(),
                Subject::Entity(e) => m.names[e as usize].clone(),
            };
            let row = rows.entry((work, name, pos.map(|p| (p.x, p.y, p.z)))).or_insert([0; 2]);
            row[0] += n[0];
            row[1] += n[1];
        }
        let rows = rows
            .into_iter()
            .map(|((work, what, pos), [idle, active])| Row {
                work,
                what,
                pos: pos.map(|(x, y, z)| Pos::new(x, y, z)),
                idle,
                active,
            })
            .collect();
        Counts { ticks: std::mem::take(&mut m.ticks), rows }
    }

    /// Counts `work` of the block `s` at `pos`.
    #[inline]
    pub(crate) fn count_block(&self, work: Work, pos: Pos, s: StateId) {
        if let Some(m) = &self.meter {
            m.borrow_mut().add(work, Subject::Block(self.block(s)), pos, 1);
        }
    }

    /// The same for whatever block is at `pos`, which is looked up only while something is measured.
    #[inline]
    pub(crate) fn count_at(&self, work: Work, pos: Pos) {
        if self.meter.is_some() {
            self.count_block(work, pos, self.get(pos));
        }
    }

    /// Counts `work` of entity `i`.
    #[inline]
    pub(crate) fn count_entity(&self, work: Work, i: usize) {
        if self.meter.is_some() {
            self.count_entity_on(work, i);
        }
    }

    #[cold]
    fn count_entity_on(&self, work: Work, i: usize) {
        let (Some(m), id) = (&self.meter, self.entity_type_id(i)) else { return };
        let m = &mut *m.borrow_mut();
        let what = Subject::Entity(m.name(&id));
        let pos = self.entities[i].block_pos();
        if work == Work::EntityTick {
            m.who = Some((what, pos));
        }
        m.add(work, what, pos, 1);
    }

    /// Counts `work` of the block `s` at `pos`, and lays the work further down at its door.
    #[inline]
    pub(crate) fn count_ticker(&self, work: Work, pos: Pos, s: StateId) {
        if let Some(m) = &self.meter {
            let what = Subject::Block(self.block(s));
            let mut m = m.borrow_mut();
            m.who = Some((what, pos));
            m.add(work, what, pos, 1);
        }
    }

    /// The same for whatever block is at `pos`, which is looked up only while something is measured.
    #[inline]
    pub(crate) fn count_ticker_at(&self, work: Work, pos: Pos) {
        if self.meter.is_some() {
            self.count_ticker(work, pos, self.get(pos));
        }
    }

    /// Counts `n` of `work` done by whatever is ticking now, or by the block at `at`.
    #[inline]
    pub(crate) fn count_current(&self, work: Work, at: Pos, n: u64) {
        if let Some(m) = &self.meter {
            let mut m = m.borrow_mut();
            let (what, pos) = m.who.unwrap_or((Subject::Block(self.block(self.get(at))), at));
            m.add(work, what, pos, n);
        }
    }

    /// Counts how the tick of the hopper at `pos` went: whether it `moved` something, or `None`
    /// where it only cooled down, and whether redstone had it `locked`.
    #[inline]
    pub(crate) fn count_hopper(&self, pos: Pos, moved: Option<bool>, locked: bool) {
        if self.meter.is_none() {
            return;
        }
        let work = match moved {
            None => Work::HopperCooling,
            Some(true) => Work::HopperMoved,
            Some(false) if locked => Work::HopperLocked,
            Some(false) => Work::HopperIdle,
        };
        self.count_at(work, pos);
    }

    /// Notes that the world stored `new` over `old`; a loaded block (`counted` false) is no work,
    /// but the light has to know of it.
    #[inline]
    pub(crate) fn count_change(&mut self, pos: Pos, old: StateId, new: StateId, counted: bool) {
        if self.meter.is_some() && old != new {
            let what = Subject::Block(self.block(if self.is_air(old) { new } else { old }));
            let m = self.meter.as_mut().expect("just seen").get_mut();
            m.changed.push((pos, old, new));
            if counted {
                m.add(Work::BlockChange, what, pos, 1);
                if m.light.differs(old, new) {
                    m.add(Work::LightCheck, what, pos, 1);
                }
            }
        }
    }

    /// `ServerChunkCache.blockChanged`: the block at `pos` has to be sent.
    #[inline]
    pub(crate) fn count_send(&mut self, pos: Pos) {
        if let Some(m) = self.meter.as_mut() {
            m.get_mut().send.insert(pos);
        }
    }

    /// What `ServerChunkCache.tick` sends, after the random ticks and before the block events:
    /// the blocks changed since the last time (`broadcastChangedChunks`), then the entities
    /// (`ChunkMap.tick`).
    pub(crate) fn count_sending(&mut self) {
        let Some(mut cell) = self.meter.take() else { return };
        let m = cell.get_mut();
        let mut blocks: Vec<Pos> = m.send.drain().collect();
        blocks.sort_by_key(|p| (p.x >> 4, p.z >> 4, p.y >> 4, p.y, p.z, p.x));
        let mut section = None;
        for p in blocks {
            let what = Subject::Block(self.block(self.get(p)));
            m.add(Work::BlockSent, what, p, 1);
            let s = (p.x >> 4, p.y >> 4, p.z >> 4);
            // The packet counts at the first of its blocks that is measured.
            if section != Some(s) && m.area.is_none_or(|a| a.contains(p)) {
                section = Some(s);
                m.add(Work::BlockPacket, what, p, 1);
            }
        }
        let mut kept = FxMap::default();
        for (i, e) in self.entities.iter().enumerate().filter(|(_, e)| e.alive) {
            let id = self.entity_type_id(i);
            let fresh = Sent { count: 0, pos: e.pos, vel: e.vel, delay: 0, riding: false, on_ground: e.on_ground };
            let mut t = m.sent.remove(&e.uid).unwrap_or(fresh);
            if update_interval(&id).is_some_and(|n| t.count % n == 0) {
                let mut packets = 0;
                if e.vehicle.is_some() {
                    t.pos = e.pos;
                    t.riding = true;
                } else {
                    t.delay += 1;
                    if tracks_deltas(&id) {
                        let diff = dist_sqr(e.vel, t.vel);
                        if diff > 1.0e-7 || diff > 0.0 && e.vel == [0.0; 3] {
                            t.vel = e.vel;
                            packets += 1;
                        }
                    }
                    let forced = t.delay > 400 || t.riding || t.on_ground != e.on_ground;
                    let arrow = matches!(e.kind, EntityKind::Arrow { .. });
                    let moved = dist_sqr(e.pos, t.pos) >= 7.6293945e-6f32 as f64;
                    if forced {
                        t.on_ground = e.on_ground;
                        t.delay = 0;
                    }
                    if forced || moved || arrow || t.count % 60 == 0 {
                        t.pos = e.pos;
                        packets += 1;
                    }
                    t.riding = false;
                }
                let what = Subject::Entity(m.name(&id));
                m.add(Work::EntityPacket, what, e.block_pos(), packets);
            }
            t.count += 1;
            kept.insert(e.uid, t);
        }
        m.sent = kept;
        self.meter = Some(cell);
    }

    /// Ends the tick for the meter.
    pub(crate) fn count_tick_done(&mut self) {
        let tick = self.ran;
        debug_assert!(self.phase != Phase::Action);
        if let Some(m) = self.meter.as_mut() {
            let m = m.get_mut();
            m.run_light(&self.world);
            m.end_tick(tick);
        }
    }
}

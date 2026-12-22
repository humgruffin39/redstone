//! What blocks are to a mob finding its way: `WalkNodeEvaluator.getPathTypeFromState` and
//! `getPathTypeStatic`, `BlockBehaviour.isPathfindable` and its overrides, the level's
//! `PathTypeCache`, the `PathNavigationRegion` a search reads, and the collision shapes the mob
//! meets.

use super::{PathComputationType, PathMob, PathType};
use crate::Sim;
use crate::entity::{Aabb, CollCtx, EPS, cell, intersects};
use crate::fluids::{Fluid, FluidKind};
use rdk_core::Pos;
use rdk_core::data::{StateId, flags};

/// The blocks a search reads: the whole level, or a `PathNavigationRegion` over the chunks
/// `chunks` (lowest and highest chunk x, then z), outside which every block is void air.
#[derive(Clone, Copy)]
pub(crate) struct View<'a> {
    pub sim: &'a Sim,
    chunks: Option<[i32; 4]>,
}

impl<'a> View<'a> {
    /// The level itself.
    pub fn level(sim: &'a Sim) -> View<'a> {
        View { sim, chunks: None }
    }

    /// `new PathNavigationRegion(level, start, end)`: the chunks holding `start` to `end`.
    pub fn region(sim: &'a Sim, start: Pos, end: Pos) -> View<'a> {
        View { sim, chunks: Some([start.x >> 4, end.x >> 4, start.z >> 4, end.z >> 4]) }
    }

    /// `getBlockState`: the region gives air above and below the world, and void air (an
    /// `EmptyLevelChunk`) outside its chunks.
    pub fn get(&self, p: Pos) -> StateId {
        let Some([x0, x1, z0, z1]) = self.chunks else { return self.sim.get(p) };
        if p.y < self.sim.min_y() || p.y > self.sim.max_y() {
            return self.sim.p.t.air;
        }
        let (cx, cz) = (p.x >> 4, p.z >> 4);
        if cx < x0 || cx > x1 || cz < z0 || cz > z1 || !self.sim.chunks.now((cx, cz)) {
            return self.sim.p.t.void_air;
        }
        self.sim.world.get(p)
    }

    /// `getFluidState`.
    pub fn fluid(&self, p: Pos) -> Option<Fluid> {
        self.sim.fluid(self.get(p))
    }
}

/// `PathfindingContext`: the blocks, the level's path type cache and where the mob stood.
#[derive(Clone, Copy)]
pub(crate) struct Ctx<'a> {
    pub view: View<'a>,
    pub mob_pos: Pos,
}

impl Ctx<'_> {
    /// `PathfindingContext.getPathTypeFromState`, through the level's cache as on a server.
    pub fn type_from_state(&self, x: i32, y: i32, z: i32) -> PathType {
        let sim = self.view.sim;
        sim.path_types.borrow_mut().get_or_compute(sim, self.view, Pos::new(x, y, z))
    }

    pub fn state(&self, p: Pos) -> StateId {
        self.view.get(p)
    }
}

/// `ServerLevel.pathTypesByPosCache`, a `PathTypeCache`: 4096 slots of path types by position,
/// which `sendBlockUpdated` clears at the block that changed. A slot keeps what it was computed
/// from, so a block changed without updating clients, or read outside a search's region, stays as
/// it was found until then.
#[derive(Clone)]
pub struct PathTypeCache {
    positions: Box<[i64; 4096]>,
    types: Box<[Option<PathType>; 4096]>,
    /// Each state's `getPathTypeFromState`, which depends on the state alone; 0 is not yet known.
    by_state: Vec<u8>,
}

impl Default for PathTypeCache {
    fn default() -> PathTypeCache {
        PathTypeCache { positions: Box::new([0; 4096]), types: Box::new([None; 4096]), by_state: Vec::new() }
    }
}

/// `BlockPos.asLong`.
pub(crate) fn as_long(p: Pos) -> i64 {
    ((p.x as i64 & 0x3ff_ffff) << 38) | (p.y as i64 & 0xfff) | ((p.z as i64 & 0x3ff_ffff) << 12)
}

/// `PathTypeCache.index`: fastutil's `HashCommon.mix` of the position, to 4096 slots.
fn slot(key: i64) -> usize {
    let mut h = (key as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    h ^= h >> 32;
    h ^= h >> 16;
    (h as i32 & 4095) as usize
}

impl PathTypeCache {
    /// `PathTypeCache.getOrCompute`.
    pub(crate) fn get_or_compute(&mut self, sim: &Sim, view: View, p: Pos) -> PathType {
        let key = as_long(p);
        let i = slot(key);
        if self.positions[i] == key
            && let Some(t) = self.types[i]
        {
            return t;
        }
        let t = self.of_state(sim, view.get(p));
        self.positions[i] = key;
        self.types[i] = Some(t);
        t
    }

    /// `PathTypeCache.invalidate`.
    pub(crate) fn invalidate(&mut self, p: Pos) {
        let key = as_long(p);
        let i = slot(key);
        if self.positions[i] == key {
            self.types[i] = None;
        }
    }

    fn of_state(&mut self, sim: &Sim, s: StateId) -> PathType {
        if self.by_state.is_empty() {
            self.by_state = vec![0; sim.p.data.states.len()];
        }
        match self.by_state[s as usize] {
            0 => {
                let t = classify(sim, s);
                self.by_state[s as usize] = t as u8 + 1;
                t
            }
            n => PathType::ALL[n as usize - 1],
        }
    }
}

fn is_water(f: Option<Fluid>) -> bool {
    f.is_some_and(|f| f.kind == FluidKind::Water)
}

fn is_lava(f: Option<Fluid>) -> bool {
    f.is_some_and(|f| f.kind == FluidKind::Lava)
}

/// `BlockBehaviour.isPathfindable` with the override the block's class runs, as the game data
/// names it.
pub fn is_pathfindable(sim: &Sim, s: StateId, t: PathComputationType) -> bool {
    use PathComputationType::*;
    let info = sim.p.info(s);
    let water = || is_water(sim.fluid(s));
    let prop = |name: &str| sim.p.data.get(s, name) == Some("true");
    let default = || match t {
        Land | Air => !sim.p.has_flag(s, flags::FULL_COLLISION),
        Water => water(),
    };
    match info.declarer("isPathfindable") {
        None => default(),
        Some("DoorBlock" | "FenceGateBlock") => t != Water && prop("open"),
        Some("TrapDoorBlock") => {
            if t == Water {
                prop("waterlogged")
            } else {
                prop("open")
            }
        }
        Some("LiquidBlock") => !is_lava(sim.fluid(s)),
        Some("PowderSnowBlock") => true,
        Some("SlabBlock" | "CopperGolemStatueBlock" | "ShelfBlock") => t == Water && water(),
        Some("SnowLayerBlock") => {
            t == Land && sim.p.data.get(s, "layers").and_then(|v| v.parse::<i32>().ok()) < Some(5)
        }
        // `VegetationBlock`: open to flyers where it has no collision (`hasCollision`, which the
        // state's empty collision shape stands for).
        Some("VegetationBlock") => t == Air && sim.p.has_flag(s, flags::EMPTY_COLLISION) || default(),
        Some(c) if NEVER.contains(&c) => false,
        Some(_) => default(),
    }
}

/// The classes whose `isPathfindable` is always false.
const NEVER: &[&str] = &[
    "AbstractBedBlock",
    "AbstractCauldronBlock",
    "AbstractSkullBlock",
    "AnvilBlock",
    "AzaleaBlock",
    "BambooStalkBlock",
    "BellBlock",
    "BrewingStandBlock",
    "CactusBlock",
    "CakeBlock",
    "CampfireBlock",
    "CandleCakeBlock",
    "ChainBlock",
    "ChestBlock",
    "ChorusPlantBlock",
    "CocoaBlock",
    "ComposterBlock",
    "ConduitBlock",
    "CrossCollisionBlock",
    "DecoratedPotBlock",
    "DragonEggBlock",
    "DriedGhastBlock",
    "EnchantingTableBlock",
    "EndPortalFrameBlock",
    "EnderChestBlock",
    "FarmlandBlock",
    "FenceBlock",
    "FlowerPotBlock",
    "GrindstoneBlock",
    "HeavyCoreBlock",
    "HopperBlock",
    "LanternBlock",
    "LecternBlock",
    "MudBlock",
    "PathBlock",
    "RespawnAnchorBlock",
    "RodBlock",
    "SculkSensorBlock",
    "SeaPickleBlock",
    "ShelfMushroomBlock",
    "SnifferEggBlock",
    "SoulSandBlock",
    "SpeleothemBlock",
    "StairBlock",
    "StonecutterBlock",
    "WallBlock",
    "WallHangingSignBlock",
    "MovingPistonBlock",
    "PistonBaseBlock",
    "PistonHeadBlock",
];

/// `NodeEvaluator.isBurningBlock`.
pub(crate) fn is_burning(sim: &Sim, s: StateId) -> bool {
    let info = sim.p.info(s);
    info.has_tag("minecraft:fire")
        || info.id == "minecraft:lava"
        || info.id == "minecraft:magma_block"
        || info.has_tag("minecraft:campfires") && sim.p.data.get(s, "lit") == Some("true")
        || info.id == "minecraft:lava_cauldron"
}

/// `WalkNodeEvaluator.getPathTypeFromState` for a state.
fn classify(sim: &Sim, s: StateId) -> PathType {
    let info = sim.p.info(s);
    let id = info.id.as_str();
    if sim.p.is_air(s) {
        return PathType::Open;
    }
    if info.has_tag("minecraft:trapdoors") || id == "minecraft:lily_pad" || id == "minecraft:big_dripleaf" {
        return PathType::Trapdoor;
    }
    if id == "minecraft:powder_snow" {
        return PathType::PowderSnow;
    }
    if id == "minecraft:cactus" || id == "minecraft:sweet_berry_bush" {
        return PathType::Damaging;
    }
    if id == "minecraft:honey_block" {
        return PathType::StickyHoney;
    }
    if id == "minecraft:cocoa" {
        return PathType::Cocoa;
    }
    if id == "minecraft:wither_rose" || info.has_tag("minecraft:speleothems") {
        return PathType::DamageCautious;
    }
    let fluid = sim.fluid(s);
    if is_lava(fluid) {
        return PathType::Lava;
    }
    if is_burning(sim, s) {
        return PathType::Fire;
    }
    let open = || sim.p.data.get(s, "open") == Some("true");
    if info.is_a("DoorBlock") {
        if open() {
            return PathType::DoorOpen;
        }
        // `DoorBlock.type().canOpenByHand()`.
        let by_hand = info.fields.get("type").and_then(|t| t.get("canOpenByHand")).and_then(|v| v.as_bool());
        return if by_hand.unwrap_or(true) { PathType::DoorWoodClosed } else { PathType::DoorIronClosed };
    }
    if info.is_a("BaseRailBlock") {
        return PathType::Rail;
    }
    if info.is_a("LeavesBlock") {
        return PathType::Leaves;
    }
    if info.has_tag("minecraft:fences") || info.has_tag("minecraft:walls") || info.is_a("FenceGateBlock") && !open() {
        return PathType::Fence;
    }
    if !is_pathfindable(sim, s, PathComputationType::Land) {
        return PathType::Blocked;
    }
    if is_water(fluid) { PathType::Water } else { PathType::Open }
}

/// `WalkNodeEvaluator.getPathTypeFromState(level, pos)`, reading the level directly.
pub fn path_type_from_state(sim: &Sim, pos: Pos) -> PathType {
    classify(sim, sim.get(pos))
}

/// `WalkNodeEvaluator.getPathTypeStatic(mob, pos)`: the type a one-block mob gives `pos`, read
/// from the level through its cache.
pub fn path_type_static(sim: &Sim, pos: Pos) -> PathType {
    let ctx = Ctx { view: View::level(sim), mob_pos: Pos::ZERO };
    get_path_type_static(&ctx, pos.x, pos.y, pos.z)
}

/// `WalkNodeEvaluator.getPathTypeStatic(context, pos)`: open air takes its type from what is
/// below, and walkable ground from the blocks around.
pub(crate) fn get_path_type_static(ctx: &Ctx, x: i32, y: i32, z: i32) -> PathType {
    let t = ctx.type_from_state(x, y, z);
    if t != PathType::Open || y < ctx.view.sim.min_y() + 1 {
        return t;
    }
    match ctx.type_from_state(x, y - 1, z) {
        PathType::Open | PathType::Water | PathType::Lava | PathType::Walkable => PathType::Open,
        PathType::Fire => PathType::Fire,
        PathType::Damaging => PathType::Damaging,
        PathType::StickyHoney => PathType::StickyHoney,
        PathType::PowderSnow => PathType::OnTopOfPowderSnow,
        PathType::DamageCautious => PathType::DamageCautious,
        PathType::Trapdoor => PathType::OnTopOfTrapdoor,
        _ => check_neighbour_blocks(ctx, x, y, z, PathType::Walkable),
    }
}

/// `WalkNodeEvaluator.checkNeighbourBlocks`: danger in the 3x3x3 around, the column itself left
/// out, colours walkable ground.
pub(crate) fn check_neighbour_blocks(ctx: &Ctx, x: i32, y: i32, z: i32, t: PathType) -> PathType {
    for dx in -1..=1 {
        for dy in -1..=1 {
            for dz in -1..=1 {
                if dx == 0 && dz == 0 {
                    continue;
                }
                match ctx.type_from_state(x + dx, y + dy, z + dz) {
                    PathType::Damaging => return PathType::DamagingInNeighbor,
                    PathType::Fire | PathType::Lava => return PathType::FireInNeighbor,
                    PathType::Water => return PathType::WaterBorder,
                    PathType::DamageCautious => return PathType::DamageCautious,
                    _ => {}
                }
            }
        }
    }
    t
}

/// `CollisionContext.of(mob)` as far as the simulator's blocks read it.
pub(crate) fn mob_ctx(mob: &PathMob) -> CollCtx {
    CollCtx { bottom: mob.pos[1], falling_block: false, fall_distance: mob.fall_distance, who: None, walks_on_snow: false, stands_on_lava: mob.stands_on_lava, ignored: [None; 2] }
}

/// `getCollisionShape(level, pos, CollisionContext.of(mob))`, relative to the block: powder snow
/// bears the mobs that walk on it, and lava sources a strider.
pub(crate) fn mob_boxes(view: View, s: StateId, p: Pos, mob: &PathMob) -> Vec<Aabb> {
    let sim = view.sim;
    let ctx = mob_ctx(mob);
    let above = |max_y: f64| ctx.bottom > p.y as f64 + max_y - 1.0e-5f32 as f64;
    let info = sim.p.info(s);
    if info.is_a("PowderSnowBlock") && mob.fall_distance <= 2.5 {
        // `PowderSnowBlock.getCollisionShape`: a mob is never descending.
        return if mob.walks_on_powder_snow && above(1.0) { vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]] } else { Vec::new() };
    }
    if info.is_a("LiquidBlock") {
        // `LiquidBlock.getCollisionShape` with `Strider.getLiquidCollisionShape`.
        let Some(f) = sim.fluid(s) else { return Vec::new() };
        let stands = mob.stands_on_lava
            && sim.p.data.get(s, "level") == Some("0")
            && f.kind == FluidKind::Lava
            && above(0.5)
            && view.fluid(p.above()).is_none_or(|a| a.kind != f.kind);
        return if stands { vec![[0.0, 0.0, 0.0, 1.0, 0.5, 1.0]] } else { Vec::new() };
    }
    sim.collision_boxes(s, p, &ctx)
}

/// `!CollisionGetter.noCollision(mob, box)` on the view: the blocks and the world border, as a
/// region has no entities.
pub(crate) fn has_collisions(view: View, mob: &PathMob, b: &Aabb) -> bool {
    if !view.sim.no_border_collision(Some(mob.pos), b) {
        return true;
    }
    for x in cell(b[0] - EPS) - 1..=cell(b[3] + EPS) + 1 {
        for y in cell(b[1] - EPS) - 1..=cell(b[4] + EPS) + 1 {
            for z in cell(b[2] - EPS) - 1..=cell(b[5] + EPS) + 1 {
                let p = Pos::new(x, y, z);
                let (fx, fy, fz) = (x as f64, y as f64, z as f64);
                for s in mob_boxes(view, view.get(p), p, mob) {
                    let w = [s[0] + fx, s[1] + fy, s[2] + fz, s[3] + fx, s[4] + fy, s[5] + fz];
                    if intersects(&w, b) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// `WalkNodeEvaluator.getFloorLevel(level, pos)`: the top of the collision shape below `pos`.
pub(crate) fn floor_level(view: View, pos: Pos) -> f64 {
    let below = pos.below();
    let boxes = view.sim.collision_boxes(view.get(below), below, &crate::projectile::empty_ctx());
    let top = boxes.iter().map(|b| b[4]).fold(f64::NEG_INFINITY, f64::max);
    below.y as f64 + if boxes.is_empty() { 0.0 } else { top }
}

/// `Block.isFaceFull(shape, Direction.UP)`: whether the boxes reaching the top cover it.
pub(crate) fn top_face_full(boxes: &[Aabb]) -> bool {
    let top: Vec<&Aabb> = boxes.iter().filter(|b| b[4] >= 1.0 - EPS && b[1] < 1.0).collect();
    let mut xs: Vec<f64> = top.iter().flat_map(|b| [b[0].max(0.0), b[3].min(1.0)]).chain([0.0, 1.0]).collect();
    let mut zs: Vec<f64> = top.iter().flat_map(|b| [b[2].max(0.0), b[5].min(1.0)]).chain([0.0, 1.0]).collect();
    xs.sort_by(f64::total_cmp);
    zs.sort_by(f64::total_cmp);
    xs.dedup();
    zs.dedup();
    xs.windows(2).filter(|w| w[0] < w[1] && w[0] >= 0.0 && w[1] <= 1.0).all(|wx| {
        zs.windows(2).filter(|w| w[0] < w[1] && w[0] >= 0.0 && w[1] <= 1.0).all(|wz| {
            let (cx, cz) = ((wx[0] + wx[1]) / 2.0, (wz[0] + wz[1]) / 2.0);
            top.iter().any(|b| b[0] <= cx && cx <= b[3] && b[2] <= cz && cz <= b[5])
        })
    })
}

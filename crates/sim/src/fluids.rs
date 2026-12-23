//! Water and lava flowing: `FlowingFluid`, `WaterFluid`, `LavaFluid`, the `LiquidBlock` hooks and
//! waterlogging (`SimpleWaterloggedBlock`).

use crate::Sim;
use crate::blocks::{Kind, P};
use crate::level::{UPDATE_LIMIT, flag};
use crate::ticks::{Tick, priority};
use rdk_core::data::{Collision, StateId, flags};
use rdk_core::{Dir, Pos};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FluidKind {
    Water,
    Lava,
}

impl FluidKind {
    /// `Fluid.getFallDistanceMultiplier`, from `Fluids`.
    pub(crate) fn fall_distance_multiplier(self) -> f32 {
        match self {
            FluidKind::Water => 0.0,
            FluidKind::Lava => 0.5,
        }
    }
}

/// A fluid state: its kind, whether it is a source, its amount (1-8) and whether it is falling.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Fluid {
    pub kind: FluidKind,
    pub source: bool,
    pub amount: u8,
    pub falling: bool,
}

impl Fluid {
    pub fn source(kind: FluidKind) -> Fluid {
        Fluid { kind, source: true, amount: 8, falling: false }
    }

    pub fn flowing(kind: FluidKind, amount: u8, falling: bool) -> Fluid {
        Fluid { kind, source: false, amount, falling }
    }

    /// The fluid's type as scheduled ticks key it: a source and what flows from it are one type.
    pub fn type_id(self) -> u32 {
        self.kind as u32
    }

    /// Reads a state's fluid from the game data's `minecraft:water:7` form, with `:source` after it
    /// for a source. Fluid at level 8 that is no source is falling.
    pub fn parse(text: &str) -> Option<Fluid> {
        let (text, source) = text.strip_suffix(":source").map_or((text, false), |t| (t, true));
        let (name, amount) = text.rsplit_once(':')?;
        let amount: u8 = amount.parse().ok()?;
        let kind = match name {
            "minecraft:water" => FluidKind::Water,
            "minecraft:lava" => FluidKind::Lava,
            _ => return None,
        };
        Some(Fluid { kind, source, amount, falling: !source && amount == 8 })
    }

    /// `FluidState.getOwnHeight`.
    pub(crate) fn height(self) -> f32 {
        self.amount as f32 / 9.0
    }
}

/// The type a spreading fluid would leave: `None` for empty.
type FluidType = Option<(FluidKind, bool)>;

fn type_of(f: Option<Fluid>) -> FluidType {
    f.map(|f| (f.kind, f.source))
}

impl Sim {
    pub(crate) fn fluid(&self, s: StateId) -> Option<Fluid> {
        self.p.fluids[s as usize]
    }

    pub(crate) fn fluid_at(&self, pos: Pos) -> Option<Fluid> {
        self.fluid(self.get(pos))
    }

    fn tick_delay(&self, kind: FluidKind) -> i32 {
        match kind {
            FluidKind::Water => 5,
            FluidKind::Lava if self.dimension_type().fast_lava => 10,
            FluidKind::Lava => 30,
        }
    }

    fn drop_off(&self, kind: FluidKind) -> i32 {
        match kind {
            FluidKind::Water => 1,
            FluidKind::Lava if self.dimension_type().fast_lava => 1,
            FluidKind::Lava => 2,
        }
    }

    fn slope_find_distance(&self, kind: FluidKind) -> i32 {
        match kind {
            FluidKind::Water => 4,
            FluidKind::Lava if self.dimension_type().fast_lava => 4,
            FluidKind::Lava => 2,
        }
    }

    fn can_convert_to_source(&self, kind: FluidKind) -> bool {
        match kind {
            FluidKind::Water => self.rules.water_source_conversion,
            FluidKind::Lava => self.rules.lava_source_conversion,
        }
    }

    /// `FluidState.createLegacyBlock`: the water or lava block holding the fluid, or air.
    pub(crate) fn legacy_block(&self, f: Option<Fluid>) -> StateId {
        let Some(f) = f else { return self.air() };
        let block = match f.kind {
            FluidKind::Water => self.p.t.water,
            FluidKind::Lava => self.p.t.lava,
        };
        let level = if f.source { 0 } else { 8 - f.amount.min(8) as i32 + if f.falling { 8 } else { 0 } };
        self.p.with_int(self.p.default_of(block), P::Level, level)
    }

    /// `Level.scheduleTick` for a fluid.
    /// `scheduleTick(pos, Fluids.WATER, getTickDelay)`, as a waterlogged block does when it
    /// changes shape on its own.
    pub(crate) fn schedule_water(&mut self, pos: Pos) {
        let water = Fluid { kind: FluidKind::Water, source: true, amount: 8, falling: false };
        self.schedule_fluid(pos, water, self.tick_delay(FluidKind::Water));
    }

    pub(crate) fn schedule_fluid(&mut self, pos: Pos, f: Fluid, delay: i32) {
        let sub = self.next_sub();
        let trigger = (self.time as i64 + delay as i64).max(0) as u64;
        let cause = self.cause();
        if !self.chunks.registered(pos) {
            return;
        }
        self.fluid_ticks.schedule(Tick { pos, block: f.type_id(), trigger, priority: priority::NORMAL, sub, cause });
    }

    /// Runs the fluid ticks due this game tick, as `ServerLevel.tickFluid`.
    pub(crate) fn run_fluid_ticks(&mut self) {
        self.fluid_ticks.collect(self.time, |c| self.chunks.runs_scheduled_ticks(c));
        while let Some(t) = self.fluid_ticks.next_due() {
            self.phase = crate::Phase::FluidTick;
            if self.fluid_at(t.pos).map(Fluid::type_id) == Some(t.block) {
                let id =
                    self.queued_node(t.cause, crate::causes::Via::Scheduled, t.pos, crate::causes::What::FluidTicked);
                let saved = self.enter((id, crate::causes::Via::Direct));
                self.count_ticker_at(crate::meter::Work::FluidTick, t.pos);
                self.flowing_tick(t.pos);
                self.leave(saved);
            }
        }
        self.fluid_ticks.finish();
    }

    fn is_liquid_container(&self, s: StateId) -> bool {
        self.p.info(s).is_a("LiquidBlockContainer")
    }

    /// `FlowingFluid.canHoldAnyFluid`.
    fn can_hold_any(&self, s: StateId) -> bool {
        self.is_liquid_container(s) || self.p.info(s).has_tag("minecraft:washed_away_by_fluids")
    }

    /// `FlowingFluid.canHoldSpecificFluid`: waterloggable blocks take only still water.
    fn can_hold_specific(&self, s: StateId, t: FluidType) -> bool {
        if !self.is_liquid_container(s) {
            return true;
        }
        self.p.info(s).is_a("SimpleWaterloggedBlock") && t == Some((FluidKind::Water, true))
    }

    /// The collision face of `s` toward `d`, as 16 rows of 16 bits.
    pub(crate) fn face(&self, s: StateId, d: Dir) -> [u16; 16] {
        match self.p.data.state(s).collision {
            Collision::Shape { faces: f, .. } => self.p.data.faces[f[d as usize] as usize],
            _ => [0; 16],
        }
    }

    /// `FlowingFluid.canPassThroughWall`.
    fn can_pass_wall(&self, d: Dir, from: StateId, to: StateId) -> bool {
        let (a, b) = (self.p.data.state(from).collision, self.p.data.state(to).collision);
        match (a, b) {
            (_, Collision::Block) | (Collision::Block, _) => false,
            (Collision::Empty, Collision::Empty) => true,
            _ => {
                let (x, y) = (self.face(from, d), self.face(to, d.opposite()));
                !(0..16).all(|i| x[i] | y[i] == 0xffff)
            }
        }
    }

    fn same_kind(f: Option<Fluid>, kind: FluidKind) -> bool {
        f.is_some_and(|f| f.kind == kind)
    }

    /// `FlowingFluid.canMaybePassThrough`.
    fn can_maybe_pass(&self, kind: FluidKind, from: StateId, d: Dir, to: StateId) -> bool {
        let tf = self.fluid(to);
        !(Self::same_kind(tf, kind) && tf.is_some_and(|f| f.source))
            && self.can_hold_any(to)
            && self.can_pass_wall(d, from, to)
    }

    /// `FlowingFluid.isWaterHole`.
    fn is_hole(&self, kind: FluidKind, top: StateId, bottom: StateId) -> bool {
        if !self.can_pass_wall(Dir::Down, top, bottom) {
            return false;
        }
        Self::same_kind(self.fluid(bottom), kind)
            || (self.can_hold_any(bottom) && self.can_hold_specific(bottom, Some((kind, false))))
    }

    /// `FluidState.canBeReplacedWith`.
    fn can_be_replaced(&self, current: Option<Fluid>, by: FluidType, d: Dir, at: Pos) -> bool {
        let by_water = matches!(by, Some((FluidKind::Water, _)));
        match current {
            None => true,
            Some(f) if f.kind == FluidKind::Water => d == Dir::Down && !by_water,
            Some(f) => {
                let height = if Self::same_kind(self.fluid_at(at.above()), f.kind) { 1.0 } else { f.height() };
                height >= 0.444_444_45 && by_water
            }
        }
    }

    /// `FlowingFluid.getNewLiquid`: what fluid `pos` would hold, fed by its neighbours.
    fn new_liquid(&self, kind: FluidKind, pos: Pos, s: StateId) -> Option<Fluid> {
        let (mut highest, mut sources) = (0u8, 0);
        for d in Dir::HORIZONTAL {
            let ns = self.get(pos.offset(d));
            if let Some(nf) = self.fluid(ns)
                && nf.kind == kind
                && self.can_pass_wall(d, s, ns)
            {
                if nf.source {
                    sources += 1;
                }
                highest = highest.max(nf.amount);
            }
        }
        if sources >= 2 && self.can_convert_to_source(kind) {
            let below = self.get(pos.below());
            let bf = self.fluid(below);
            if self.p.has_flag(below, flags::SOLID) || (Self::same_kind(bf, kind) && bf.is_some_and(|f| f.source)) {
                return Some(Fluid::source(kind));
            }
        }
        let above = self.get(pos.above());
        if Self::same_kind(self.fluid(above), kind) && self.can_pass_wall(Dir::Up, s, above) {
            return Some(Fluid::flowing(kind, 8, true));
        }
        let amount = highest as i32 - self.drop_off(kind);
        (amount > 0).then(|| Fluid::flowing(kind, amount as u8, false))
    }

    /// `FlowingFluid.getSlopeDistance`.
    fn slope_distance(&self, kind: FluidKind, pos: Pos, pass: i32, from: Dir, s: StateId) -> i32 {
        let mut lowest = 1000;
        for d in Dir::HORIZONTAL {
            if d == from {
                continue;
            }
            let tp = pos.offset(d);
            let ts = self.get(tp);
            if self.can_maybe_pass(kind, s, d, ts) && self.can_hold_specific(ts, Some((kind, false))) {
                if self.is_hole(kind, ts, self.get(tp.below())) {
                    return pass;
                }
                if pass < self.slope_find_distance(kind) {
                    lowest = lowest.min(self.slope_distance(kind, tp, pass + 1, d.opposite(), ts));
                }
            }
        }
        lowest
    }

    /// `FlowingFluid.getSpread`, in the direction order of the game's `EnumMap`.
    fn get_spread(&self, kind: FluidKind, pos: Pos, s: StateId) -> Vec<(Dir, Option<Fluid>)> {
        let mut lowest = 1000;
        let mut out: Vec<(Dir, Option<Fluid>)> = Vec::new();
        for d in Dir::HORIZONTAL {
            let tp = pos.offset(d);
            let ts = self.get(tp);
            if !self.can_maybe_pass(kind, s, d, ts) {
                continue;
            }
            let nf = self.new_liquid(kind, tp, ts);
            if !self.can_hold_specific(ts, type_of(nf)) {
                continue;
            }
            let dist = if self.is_hole(kind, ts, self.get(tp.below())) {
                0
            } else {
                self.slope_distance(kind, tp, 1, d.opposite(), ts)
            };
            if dist < lowest {
                out.clear();
            }
            if dist <= lowest {
                if self.can_be_replaced(self.fluid(ts), type_of(nf), d, tp) {
                    out.push((d, nf));
                }
                lowest = dist;
            }
        }
        out.sort_by_key(|(d, _)| *d as u8);
        out
    }

    fn source_neighbours(&self, kind: FluidKind, pos: Pos) -> usize {
        Dir::HORIZONTAL
            .into_iter()
            .filter(|&d| self.fluid_at(pos.offset(d)).is_some_and(|f| f.kind == kind && f.source))
            .count()
    }

    /// `FlowingFluid.tick`.
    fn flowing_tick(&mut self, pos: Pos) {
        let mut s = self.get(pos);
        let Some(f) = self.fluid(s) else { return };
        let mut f = Some(f);
        let old = f.unwrap();
        if !old.source {
            let new = self.new_liquid(old.kind, pos, s);
            let delay = self.spread_delay(pos, old, new);
            match new {
                None => {
                    f = None;
                    s = self.air();
                    self.set_block(pos, s, flag::ALL);
                }
                Some(n) if n != old => {
                    f = Some(n);
                    s = self.legacy_block(f);
                    self.set_block(pos, s, flag::ALL);
                    self.schedule_fluid(pos, n, delay);
                }
                _ => {}
            }
        }
        if let Some(f) = f {
            self.spread(pos, s, f);
        }
    }

    /// `getSpreadDelay`: rising lava waits four times as long, three times in four.
    fn spread_delay(&mut self, pos: Pos, old: Fluid, new: Option<Fluid>) -> i32 {
        let d = self.tick_delay(old.kind);
        // `FluidState.getHeight(level, pos)` is 1 for both when the same fluid is above.
        let same_above = self.fluid_at(pos.above()).is_some_and(|f| f.kind == old.kind);
        if old.kind == FluidKind::Lava
            && let Some(n) = new
            && !old.falling
            && !n.falling
            && !same_above
            && n.height() > old.height()
        {
            self.chance(pos, "rising lava waits four times as long, three times in four");
            if self.random.next_int(4) != 0 {
                return d * 4;
            }
        }
        d
    }

    /// `FlowingFluid.spread`.
    fn spread(&mut self, pos: Pos, s: StateId, f: Fluid) {
        let kind = f.kind;
        let below = pos.below();
        let bs = self.get(below);
        if self.can_maybe_pass(kind, s, Dir::Down, bs) {
            let nf = self.new_liquid(kind, below, bs);
            if self.can_be_replaced(self.fluid(bs), type_of(nf), Dir::Down, below)
                && self.can_hold_specific(bs, type_of(nf))
            {
                self.spread_to(kind, below, bs, Dir::Down, nf);
                if self.source_neighbours(kind, pos) >= 3 {
                    self.spread_to_sides(pos, f, s);
                }
                return;
            }
        }
        if f.source || !self.is_hole(kind, s, bs) {
            self.spread_to_sides(pos, f, s);
        }
    }

    fn spread_to_sides(&mut self, pos: Pos, f: Fluid, s: StateId) {
        let n = if f.falling { 7 } else { f.amount as i32 - self.drop_off(f.kind) };
        if n > 0 {
            for (d, nf) in self.get_spread(f.kind, pos, s) {
                let np = pos.offset(d);
                let ns = self.get(np);
                self.spread_to(f.kind, np, ns, d, nf);
            }
        }
    }

    /// `FlowingFluid.spreadTo`, with lava turning water below it into stone.
    fn spread_to(&mut self, kind: FluidKind, pos: Pos, s: StateId, d: Dir, target: Option<Fluid>) {
        if kind == FluidKind::Lava && d == Dir::Down && Self::same_kind(self.fluid(s), FluidKind::Water) {
            if self.p.kind(s) == Kind::Liquid {
                let stone = self.p.default_of(self.p.t.stone);
                self.set_block(pos, stone, flag::ALL);
            }
            return;
        }
        if self.is_liquid_container(s) {
            if let Some(t) = target {
                self.place_liquid(pos, s, t);
            }
            return;
        }
        // `Level.destroyBlock`: the block drops and leaves air first. A liquid leaves itself, which
        // changes nothing.
        if !self.is_air(s) && self.p.kind(s) != Kind::Liquid {
            self.destroy_block(pos, true, UPDATE_LIMIT);
        }
        self.set_block(pos, self.legacy_block(target), flag::ALL);
    }

    /// `LiquidBlockContainer.placeLiquid`: a source waterlogs the block, and puts out a campfire
    /// or candle.
    pub(crate) fn place_liquid(&mut self, pos: Pos, s: StateId, f: Fluid) -> bool {
        let info = self.p.info(s);
        if !info.is_a("SimpleWaterloggedBlock")
            || !self.p.has(s, P::Waterlogged)
            || self.p.flag(s, P::Waterlogged)
            || f.kind != FluidKind::Water
            || !f.source
            || info.is_a("SlabBlock") && self.p.data.get(s, "type") == Some("double")
        {
            return false;
        }
        let wet = self.p.with_flag(s, P::Waterlogged, true);
        let lit = self.p.data.get(s, "lit") == Some("true");
        let event = |sim: &mut Sim| sim.game_event_at(crate::vibration::GameEvent::BlockChange, pos, crate::vibration::Context::default());
        if lit && info.is_a("CampfireBlock") {
            // `CampfireBlock.douse` comes before the block changes.
            event(self);
            self.set_block(pos, self.p.data.with(wet, "lit", "false"), flag::ALL);
        } else if lit && info.is_a("CandleBlock") {
            // `AbstractCandleBlock.extinguish`.
            self.extinguish(pos, wet);
            event(self);
        } else {
            self.set_block(pos, wet, flag::ALL);
        }
        self.schedule_fluid(pos, f, self.tick_delay(f.kind));
        true
    }

    /// `LiquidBlock.shouldSpreadLiquid`: lava meeting water hardens instead, and water beside blue
    /// ice freezes to brittle ice.
    fn should_spread(&mut self, pos: Pos, s: StateId) -> bool {
        let Some(f) = self.fluid(s) else { return false };
        if f.kind == FluidKind::Water {
            if Dir::HORIZONTAL.iter().any(|&d| self.is(self.get(pos.offset(d)), self.p.t.blue_ice)) {
                self.set_block(pos, self.p.default_of(self.p.t.brittle_ice), flag::ALL);
                return false;
            }
            return true;
        }
        let soul_soil = self.p.info(self.get(pos.below())).id == "minecraft:soul_soil";
        for d in [Dir::Up, Dir::North, Dir::South, Dir::West, Dir::East] {
            let np = pos.offset(d);
            if Self::same_kind(self.fluid_at(np), FluidKind::Water) {
                let b = if f.source { self.p.t.obsidian } else { self.p.t.cobblestone };
                self.set_block(pos, self.p.default_of(b), flag::ALL);
                return false;
            }
            if soul_soil && self.is(self.get(np), self.p.t.blue_ice) {
                self.set_block(pos, self.p.default_of(self.p.t.basalt), flag::ALL);
                return false;
            }
        }
        true
    }

    /// `LiquidBlock.onPlace` and `neighborChanged`.
    pub(crate) fn liquid_check(&mut self, s: StateId, pos: Pos) {
        if self.should_spread(pos, s)
            && let Some(f) = self.fluid(s)
        {
            self.schedule_fluid(pos, f, self.tick_delay(f.kind));
        }
        let below = self.get(pos.below());
        self.liquid_bubbles(s, pos, below);
    }

    /// `LiquidBlock.updateShape`, and the water tick every waterlogged block schedules there.
    pub(crate) fn liquid_shape(&mut self, s: StateId, pos: Pos, dir: Dir, ns: StateId) {
        let Some(f) = self.fluid(s) else { return };
        if self.p.kind(s) == Kind::Liquid {
            if f.source || self.fluid(ns).is_some_and(|n| n.source) {
                self.schedule_fluid(pos, f, self.tick_delay(f.kind));
            }
            if dir == Dir::Down {
                self.liquid_bubbles(s, pos, ns);
            }
        } else if self.p.has(s, P::Waterlogged) && self.p.flag(s, P::Waterlogged) {
            self.schedule_fluid(pos, f, self.tick_delay(f.kind));
        }
    }
}

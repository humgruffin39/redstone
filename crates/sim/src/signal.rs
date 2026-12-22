//! Reading signals, as `SignalGetter` and each block's `getSignal` and `getDirectSignal`.

use crate::Sim;
use crate::blocks::{Kind, P};
use crate::meter::Work;
use crate::world::Data;
use rdk_core::data::{StateId, Support, flags};
use rdk_core::{Dir, Pos};

impl Sim {
    /// `isRedstoneConductor`.
    pub(crate) fn conductor(&self, s: StateId) -> bool {
        self.p.has_flag(s, flags::CONDUCTOR)
    }

    /// `isSignalSource`; wire stops being one while it measures its own input.
    pub(crate) fn signal_source(&self, s: StateId) -> bool {
        if self.p.kind(s) == Kind::Wire { self.should_signal } else { self.p.has_flag(s, flags::SIGNAL_SOURCE) }
    }

    pub(crate) fn sturdy(&self, s: StateId, face: Dir, support: Support) -> bool {
        self.p.data.state(s).sturdy(face, support)
    }

    /// `isFaceSturdy` with full support.
    pub(crate) fn sturdy_at(&self, pos: Pos, face: Dir) -> bool {
        self.sturdy_pos(pos, face, Support::Full)
    }

    /// `isFaceSturdy` of the block at `pos`. A moving piston has no fixed shape: its block
    /// entity's collision shape, which follows the move's progress, holds things up.
    pub(crate) fn sturdy_pos(&self, pos: Pos, face: Dir, support: Support) -> bool {
        let s = self.get(pos);
        if self.p.kind(s) == Kind::MovingPiston
            && let Some(m) = self.bes.moving(pos)
        {
            return crate::push::boxes_support(&self.moving_boxes(m), face, support);
        }
        if let Some(holds) = self.open_shulker_supports(pos, face, support) {
            return holds;
        }
        self.sturdy(s, face, support)
    }

    pub(crate) fn is_diode(&self, s: StateId) -> bool {
        matches!(self.p.kind(s), Kind::Repeater | Kind::Comparator)
    }

    /// The face a lever or button is attached through, as `getConnectedDirection`.
    pub(crate) fn attached_dir(&self, s: StateId) -> Dir {
        match self.p.text(s, P::Face) {
            "ceiling" => Dir::Down,
            "floor" => Dir::Up,
            _ => self.p.dir(s, P::Facing),
        }
    }

    /// `ownSignal`.
    pub(crate) fn own_signal(&self, s: StateId, pos: Pos) -> i32 {
        let p = &self.p;
        match p.kind(s) {
            Kind::Wire => p.index(s, P::Power) as i32,
            Kind::Repeater => {
                if p.flag(s, P::Powered) {
                    15
                } else {
                    0
                }
            }
            Kind::Comparator => {
                if p.flag(s, P::Powered) {
                    self.comparator_output(pos)
                } else {
                    0
                }
            }
            Kind::RedstoneTorch | Kind::RedstoneWallTorch => {
                if p.flag(s, P::Lit) {
                    15
                } else {
                    0
                }
            }
            Kind::Observer | Kind::Lever | Kind::Button | Kind::DetectorRail => {
                if p.flag(s, P::Powered) {
                    15
                } else {
                    0
                }
            }
            Kind::PressurePlate => {
                if p.has(s, P::Power) {
                    p.index(s, P::Power) as i32
                } else if p.flag(s, P::Powered) {
                    15
                } else {
                    0
                }
            }
            Kind::Target | Kind::DaylightDetector => p.index(s, P::Power) as i32,
            _ if p.info(s).is_a("JukeboxBlock") => self.jukebox_signal(pos),
            // `TrappedChestBlock.getSignal`: how many hold it open.
            _ if p.info(s).is_a("TrappedChestBlock") => self.chest_open_count(pos).clamp(0, 15),
            _ if p.info(s).is_a("TestBlock") => self.test_signal(s, pos),
            _ => self.data_signal(s, Dir::Up, false),
        }
    }

    pub(crate) fn comparator_output(&self, pos: Pos) -> i32 {
        match self.bes.get(pos).map(|b| &b.data) {
            Some(Data::Comparator { output }) => *output,
            _ => 0,
        }
    }

    fn data_signal(&self, s: StateId, dir: Dir, strong: bool) -> i32 {
        let st = self.p.data.state(s);
        let a = if strong { st.strong } else { st.weak };
        a.map_or(0, |a| a[dir.index()] as i32)
    }

    /// `BlockState.getSignal`. `dir` points from the asking block to this one, as the game passes it.
    pub(crate) fn state_signal(&self, s: StateId, pos: Pos, dir: Dir) -> i32 {
        let p = &self.p;
        match p.kind(s) {
            Kind::Wire => self.wire_signal(s, pos, dir),
            Kind::Repeater | Kind::Comparator | Kind::Observer => {
                if p.dir(s, P::Facing) == dir {
                    self.own_signal(s, pos)
                } else {
                    0
                }
            }
            Kind::RedstoneTorch => {
                if dir != Dir::Up {
                    self.own_signal(s, pos)
                } else {
                    0
                }
            }
            Kind::RedstoneWallTorch => {
                if p.dir(s, P::Facing) != dir {
                    self.own_signal(s, pos)
                } else {
                    0
                }
            }
            Kind::Lever
            | Kind::Button
            | Kind::Target
            | Kind::PressurePlate
            | Kind::DetectorRail
            | Kind::DaylightDetector => self.own_signal(s, pos),
            _ if p.info(s).is_a("JukeboxBlock") => self.jukebox_signal(pos),
            _ if p.info(s).is_a("TrappedChestBlock") => self.own_signal(s, pos),
            // `BlockBehaviour.getSignal` is `ownSignal`.
            _ if p.info(s).is_a("TestBlock") => self.test_signal(s, pos),
            _ => self.data_signal(s, dir, false),
        }
    }

    /// `BlockState.getDirectSignal`.
    pub(crate) fn state_direct_signal(&self, s: StateId, pos: Pos, dir: Dir) -> i32 {
        let p = &self.p;
        match p.kind(s) {
            Kind::Wire => {
                if self.should_signal {
                    self.wire_signal(s, pos, dir)
                } else {
                    0
                }
            }
            Kind::Repeater | Kind::Comparator | Kind::Observer => self.state_signal(s, pos, dir),
            Kind::RedstoneTorch | Kind::RedstoneWallTorch => {
                if dir == Dir::Down {
                    self.state_signal(s, pos, dir)
                } else {
                    0
                }
            }
            Kind::Lever | Kind::Button => {
                if p.flag(s, P::Powered) && self.attached_dir(s) == dir {
                    15
                } else {
                    0
                }
            }
            Kind::PressurePlate | Kind::DetectorRail => {
                if dir == Dir::Up {
                    self.own_signal(s, pos)
                } else {
                    0
                }
            }
            Kind::Target | Kind::DaylightDetector => 0,
            // `TrappedChestBlock.getDirectSignal`: upward only.
            _ if p.info(s).is_a("TrappedChestBlock") => {
                if dir == Dir::Up {
                    self.own_signal(s, pos)
                } else {
                    0
                }
            }
            _ => self.data_signal(s, dir, true),
        }
    }

    /// `SignalGetter.getDirectSignal`.
    pub(crate) fn direct_signal(&self, pos: Pos, dir: Dir) -> i32 {
        self.state_direct_signal(self.get(pos), pos, dir)
    }

    /// `SignalGetter.getDirectSignalTo`: the strongest strong power into a block.
    pub(crate) fn direct_signal_to(&self, pos: Pos) -> i32 {
        let mut best = 0;
        for d in Dir::ALL {
            self.count_doing(Work::SignalLook, 1);
            best = best.max(self.direct_signal(pos.offset(d), d));
            if best >= 15 {
                return best;
            }
        }
        best
    }

    /// `SignalGetter.getSignal`: the signal from the block at `pos` toward `dir`, counting strong power through conductors.
    pub(crate) fn signal(&self, pos: Pos, dir: Dir) -> i32 {
        let s = self.get(pos);
        self.count_doing(Work::SignalLook, 1);
        let sig = self.state_signal(s, pos, dir);
        if self.conductor(s) && self.conductor_at(pos) { sig.max(self.direct_signal_to(pos)) } else { sig }
    }

    pub(crate) fn has_signal(&self, pos: Pos, dir: Dir) -> bool {
        self.signal(pos, dir) > 0
    }

    /// `SignalGetter.hasNeighborSignal`.
    pub(crate) fn has_neighbor_signal(&self, pos: Pos) -> bool {
        Dir::ALL.iter().any(|&d| self.signal(pos.offset(d), d) > 0)
    }

    /// `SignalGetter.getBestNeighborSignal`.
    pub(crate) fn best_neighbor_signal(&self, pos: Pos) -> i32 {
        let mut best = 0;
        for d in Dir::ALL {
            let s = self.signal(pos.offset(d), d);
            if s >= 15 {
                return 15;
            }
            best = best.max(s);
        }
        best
    }

    /// `SignalGetter.getBestOwnOrNeighbourSignal`.
    pub(crate) fn best_own_or_neighbour_signal(&self, pos: Pos) -> i32 {
        let s = self.get(pos);
        let own = if self.signal_source(s) { self.own_signal(s, pos) } else { 0 };
        self.best_neighbor_signal(pos).max(own)
    }

    /// `SignalGetter.getControlInputSignal`: a diode's side input.
    pub(crate) fn control_input_signal(&self, pos: Pos, dir: Dir, only_diodes: bool) -> i32 {
        self.count_doing(Work::SignalLook, 1);
        let s = self.get(pos);
        if only_diodes {
            if self.is_diode(s) { self.direct_signal(pos, dir) } else { 0 }
        } else if self.is(s, self.p.t.redstone_block) {
            15
        } else if self.p.kind(s) == Kind::Wire {
            self.p.index(s, P::Power) as i32
        } else if self.signal_source(s) {
            self.direct_signal(pos, dir)
        } else {
            0
        }
    }

    /// `shouldRedstoneWireConnectTo`.
    pub(crate) fn wire_connects(&self, s: StateId, dir: Option<Dir>) -> bool {
        let p = &self.p;
        match p.kind(s) {
            Kind::Wire => true,
            Kind::Repeater => {
                let f = p.dir(s, P::Facing);
                dir == Some(f) || dir == Some(f.opposite())
            }
            Kind::Observer => dir == Some(p.dir(s, P::Facing)),
            _ => self.signal_source(s) && dir.is_some(),
        }
    }

    /// The strongest signal the block at `pos` gets from its neighbours, as `getBestNeighborSignal`.
    pub fn neighbor_signal(&self, pos: Pos) -> i32 {
        self.best_neighbor_signal(pos)
    }

    /// What a comparator reads from the block at `pos`, or `None` when it has nothing to read. A
    /// shelf is read from behind, the one side that answers.
    pub fn read_by_comparator(&self, pos: Pos) -> Option<i32> {
        let s = self.get(pos);
        let from = if self.p.info(s).is_a("ShelfBlock") { self.p.dir(s, P::Facing).opposite() } else { Dir::North };
        self.p.has_flag(s, flags::ANALOG).then(|| self.analog(s, pos, from))
    }

    /// `getAnalogOutputSignal`, read from the side `from` (the direction the game passes).
    pub(crate) fn analog(&self, s: StateId, pos: Pos, from: Dir) -> i32 {
        let info = self.p.info(s);
        if info.is_a("ChestBlock") {
            return self.chest_signal(s, pos);
        }
        if self.p.kind(s) == Kind::DetectorRail {
            return self.detector_analog(s, pos);
        }
        if let Some(n) = self.be_analog(s, pos) {
            return n;
        }
        // Blocks whose output the game reads from the world, which the data cannot hold.
        if self.p.kind(s) == Kind::CopperBulb {
            return if self.p.flag(self.get(pos), P::Lit) { 15 } else { 0 };
        }
        if info.is_a("SculkSensorBlock") {
            let active = self.p.data.get(s, "sculk_sensor_phase") == Some("active");
            return match self.listening(pos) {
                Some(l) if active => l.level,
                _ => 0,
            };
        }
        if info.is_a("CommandBlock") {
            return match self.be_field(pos, "SuccessCount") {
                Some(rdk_core::nbt::Nbt::Int(n)) => n,
                _ => 0,
            };
        }
        if self.p.kind(s) == Kind::Crafter {
            return match self.bes.get(pos).map(|b| &b.data) {
                Some(Data::Container(inv)) => (0..inv.items.len())
                    .filter(|&i| inv.items[i].is_some() || inv.disabled & (1 << i) != 0)
                    .count() as i32,
                _ => 0,
            };
        }
        if info.is_a("JukeboxBlock") {
            return self.jukebox_analog(pos);
        }
        if let Some(n) = self.container_signal(pos) {
            return n;
        }
        if info.is_a("DecoratedPotBlock") {
            return self.pot_signal(pos);
        }
        if info.is_a("ChiseledBookShelfBlock") {
            return match self.be_field(pos, "last_interacted_slot") {
                Some(rdk_core::nbt::Nbt::Int(n)) => n + 1,
                _ => 0,
            };
        }
        if info.is_a("ShelfBlock") {
            if from != self.p.dir(s, P::Facing).opposite() {
                return 0;
            }
            let mut bits = 0;
            if let Some(rdk_core::nbt::Nbt::List(items)) = self.be_field(pos, "Items") {
                for it in items {
                    let rdk_core::nbt::Nbt::Compound(m) = &it else { continue };
                    let slot = match m.get("Slot") {
                        Some(rdk_core::nbt::Nbt::Byte(n)) => *n as i32,
                        Some(rdk_core::nbt::Nbt::Int(n)) => *n,
                        _ => continue,
                    };
                    if (0..3).contains(&slot) && self.stack_from_nbt(&it).is_some_and(|s| s.count > 0) {
                        bits |= 1 << slot;
                    }
                }
            }
            return bits;
        }
        if info.is_a("LecternBlock") {
            return if self.p.flag(s, P::HasBook) { self.lectern_signal(pos) } else { 0 };
        }
        self.p.data.state(s).analog.max(0) as i32
    }

    fn be_field(&self, pos: Pos, key: &str) -> Option<rdk_core::nbt::Nbt> {
        match self.bes.get(pos).and_then(|b| b.nbt.as_ref()) {
            Some(rdk_core::nbt::Nbt::Compound(m)) => m.get(key).cloned(),
            _ => None,
        }
    }

    /// A decorated pot holds one stack, read as a one-slot container.
    fn pot_signal(&self, pos: Pos) -> i32 {
        let tag = self.bes.get(pos).and_then(|b| b.nbt.as_ref());
        let item = match tag {
            Some(rdk_core::nbt::Nbt::Compound(m)) => m.get("item"),
            _ => None,
        };
        let Some(st) = item.and_then(|i| self.stack_from_nbt(i)) else { return 0 };
        lerp_discrete(st.count as f32 / st.max.clamp(1, 99) as f32)
    }

    /// `LecternBlockEntity.getRedstoneSignal`: how far through its book it is open. A lectern
    /// that says it has a book but holds none reads 14, as an empty book counts as at its end.
    fn lectern_signal(&self, pos: Pos) -> i32 {
        let has = self.lectern_book(pos).is_some();
        let (page, count) = (self.lectern_page(pos), self.lectern_page_count(pos));
        let progress = if count > 1 { page as f32 / (count as f32 - 1.0) } else { 1.0 };
        (progress * 14.0).floor() as i32 + has as i32
    }

    fn container_signal(&self, pos: Pos) -> Option<i32> {
        match self.bes.get(pos).map(|b| &b.data) {
            Some(Data::Container(inv)) => {
                self.count_doing(Work::ContainerSlot, inv.items.len() as u64);
                Some(lerp_discrete(fill(inv) / inv.items.len() as f32))
            }
            _ => None,
        }
    }

    /// `ChestBlock.getContainer`: a blocked chest reads as empty; a double chest reads both halves,
    /// slot after slot into one `float`.
    fn chest_signal(&self, _s: StateId, pos: Pos) -> i32 {
        let Some(halves) = self.chest_halves(pos, false) else { return 0 };
        let (mut total, mut size) = (0.0f32, 0usize);
        for at in halves {
            if let Some(Data::Container(inv)) = self.bes.get(at).map(|b| &b.data) {
                total = fullness(inv).fold(total, |sum, f| sum + f);
                size += inv.items.len();
                self.count_doing(Work::ContainerSlot, inv.items.len() as u64);
            }
        }
        if size == 0 { 0 } else { lerp_discrete(total / size as f32) }
    }
}

/// The summed fullness of each slot, as `getRedstoneSignalFromContainer` adds it up.
pub(crate) fn fill(inv: &crate::world::Inventory) -> f32 {
    fullness(inv).sum()
}

fn fullness(inv: &crate::world::Inventory) -> impl Iterator<Item = f32> {
    inv.items.iter().flatten().map(|st| st.count as f32 / st.max.clamp(1, 99) as f32)
}

/// `Mth.lerpDiscrete(t, 0, 15)`.
pub(crate) fn lerp_discrete(t: f32) -> i32 {
    (t * 14.0).floor() as i32 + if t > 0.0 { 1 } else { 0 }
}

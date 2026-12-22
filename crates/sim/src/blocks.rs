//! What the simulator knows about each block: which game behaviour it copies, and fast access
//! to the properties that behaviour reads.

use rdk_core::Dir;
use rdk_core::data::{GameData, StateId, flags};
use std::sync::Arc;

/// The game behaviour a block follows, chosen from its Java class.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// No behaviour beyond the facts in the game data.
    Plain,
    Wire,
    Repeater,
    Comparator,
    RedstoneTorch,
    RedstoneWallTorch,
    Torch,
    WallTorch,
    Lever,
    Button,
    PressurePlate,
    Lamp,
    Observer,
    Piston,
    PistonHead,
    MovingPiston,
    Target,
    NoteBlock,
    Door,
    Trapdoor,
    FenceGate,
    Hopper,
    Dispenser,
    Crafter,
    CopperBulb,
    PoweredRail,
    DetectorRail,
    Rail,
    Tnt,
    DaylightDetector,
    Carpet,
    Fence,
    /// Water and lava.
    Liquid,
    /// Iron bars, glass panes and other `IronBarsBlock`s.
    Bars,
    Wall,
    Stairs,
    Chest,
    /// Grass, mycelium and podzol, which turn snowy under snow.
    Snowy,
    /// Sand, gravel, anvils and other `FallingBlock`s.
    Falling,
    ConcretePowder,
    CarvedPumpkin,
    Composter,
    Scaffolding,
    /// Glow lichen, sculk veins, resin clumps and other `MultifaceBlock`s.
    Multiface,
    /// Heads and skulls, which show whether they are powered.
    Skull,
    Shelf,
    BubbleColumn,
    /// A block whose behaviour the simulator does not copy; its reactions are reported as uncertain.
    Unmodelled,
}

/// The Java classes the simulator copies, most specific first.
const CLASSES: &[(&str, Kind)] = &[
    ("RedstoneWireBlock", Kind::Wire),
    ("RepeaterBlock", Kind::Repeater),
    ("ComparatorBlock", Kind::Comparator),
    ("RedstoneWallTorchBlock", Kind::RedstoneWallTorch),
    ("RedstoneTorchBlock", Kind::RedstoneTorch),
    ("WallTorchBlock", Kind::WallTorch),
    ("TorchBlock", Kind::Torch),
    ("LeverBlock", Kind::Lever),
    ("ButtonBlock", Kind::Button),
    ("BasePressurePlateBlock", Kind::PressurePlate),
    ("RedstoneLampBlock", Kind::Lamp),
    ("ObserverBlock", Kind::Observer),
    ("PistonBaseBlock", Kind::Piston),
    ("PistonHeadBlock", Kind::PistonHead),
    ("MovingPistonBlock", Kind::MovingPiston),
    ("TargetBlock", Kind::Target),
    ("NoteBlock", Kind::NoteBlock),
    ("DoorBlock", Kind::Door),
    ("TrapDoorBlock", Kind::Trapdoor),
    ("FenceGateBlock", Kind::FenceGate),
    ("HopperBlock", Kind::Hopper),
    ("CrafterBlock", Kind::Crafter),
    ("DispenserBlock", Kind::Dispenser),
    ("CopperBulbBlock", Kind::CopperBulb),
    ("PoweredRailBlock", Kind::PoweredRail),
    ("DetectorRailBlock", Kind::DetectorRail),
    ("RailBlock", Kind::Rail),
    ("TntBlock", Kind::Tnt),
    ("DaylightDetectorBlock", Kind::DaylightDetector),
    ("CarpetBlock", Kind::Carpet),
    ("LiquidBlock", Kind::Liquid),
    ("FenceBlock", Kind::Fence),
    ("IronBarsBlock", Kind::Bars),
    ("WallBlock", Kind::Wall),
    ("StairBlock", Kind::Stairs),
    ("ChestBlock", Kind::Chest),
    ("SnowyBlock", Kind::Snowy),
    ("ConcretePowderBlock", Kind::ConcretePowder),
    ("CarvedPumpkinBlock", Kind::CarvedPumpkin),
    ("ComposterBlock", Kind::Composter),
    ("ScaffoldingBlock", Kind::Scaffolding),
    ("MultifaceBlock", Kind::Multiface),
    ("AbstractSkullBlock", Kind::Skull),
    ("ShelfBlock", Kind::Shelf),
    ("BubbleColumnBlock", Kind::BubbleColumn),
    ("FallingBlock", Kind::Falling),
];

/// Behaviour methods that, overridden by a block the simulator does not copy, make it unmodelled.
const REACTIVE: &[&str] = &[
    "neighborChanged",
    "updateShape",
    "tick",
    "onPlace",
    "affectNeighborsAfterRemoval",
    "triggerEvent",
    "getSignal",
    "getDirectSignal",
    "ownSignal",
    "getAnalogOutputSignal",
    "canSurvive",
    "shouldRedstoneWireConnectTo",
];

/// Properties the copied behaviour reads.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum P {
    Power,
    Powered,
    Facing,
    Lit,
    Delay,
    Locked,
    Mode,
    Extended,
    Type,
    Short,
    Face,
    Open,
    Half,
    Hinge,
    North,
    East,
    South,
    West,
    Enabled,
    Triggered,
    Note,
    Instrument,
    InWall,
    Waterlogged,
    Shape,
    Inverted,
    Unstable,
    Crafting,
    Orientation,
    Up,
    Snowy,
    Level,
    Down,
    Distance,
    Bottom,
    HasBook,
    SideChain,
    Drag,
    Hanging,
    Layers,
}

const PROP_NAMES: &[(P, &str)] = &[
    (P::Power, "power"),
    (P::Powered, "powered"),
    (P::Facing, "facing"),
    (P::Lit, "lit"),
    (P::Delay, "delay"),
    (P::Locked, "locked"),
    (P::Mode, "mode"),
    (P::Extended, "extended"),
    (P::Type, "type"),
    (P::Short, "short"),
    (P::Face, "face"),
    (P::Open, "open"),
    (P::Half, "half"),
    (P::Hinge, "hinge"),
    (P::North, "north"),
    (P::East, "east"),
    (P::South, "south"),
    (P::West, "west"),
    (P::Enabled, "enabled"),
    (P::Triggered, "triggered"),
    (P::Note, "note"),
    (P::Instrument, "instrument"),
    (P::InWall, "in_wall"),
    (P::Waterlogged, "waterlogged"),
    (P::Shape, "shape"),
    (P::Inverted, "inverted"),
    (P::Unstable, "unstable"),
    (P::Crafting, "crafting"),
    (P::Orientation, "orientation"),
    (P::Up, "up"),
    (P::Snowy, "snowy"),
    (P::Level, "level"),
    (P::Down, "down"),
    (P::Distance, "distance"),
    (P::Bottom, "bottom"),
    (P::HasBook, "has_book"),
    (P::SideChain, "side_chain"),
    (P::Drag, "drag"),
    (P::Hanging, "hanging"),
    (P::Layers, "layers"),
];

const PROPS: usize = 40;

/// Where one property sits in a block's state ids.
#[derive(Clone, Copy)]
struct Handle {
    index: u8,
    stride: u32,
    count: u32,
}

/// Per-block facts the simulator reads on every step.
pub struct BlockFacts {
    pub kind: Kind,
    pub offset: crate::offset::Offset,
    first: StateId,
    handles: [Option<Handle>; PROPS],
}

/// The block table for one game.
pub struct Table {
    pub facts: Vec<BlockFacts>,
    pub air: StateId,
    pub void_air: StateId,
    pub wire: u32,
    pub repeater: u32,
    pub comparator: u32,
    pub redstone_block: u32,
    pub piston: u32,
    pub sticky_piston: u32,
    pub piston_head: u32,
    pub moving_piston: u32,
    pub slime: u32,
    pub honey: u32,
    pub hopper: u32,
    pub observer: u32,
    pub target: u32,
    pub water: u32,
    pub lava: u32,
    pub stone: u32,
    pub obsidian: u32,
    pub cobblestone: u32,
    pub basalt: u32,
    pub bubble_column: u32,
}

impl Table {
    pub fn new(data: &GameData) -> Table {
        let facts = data
            .blocks
            .iter()
            .map(|b| {
                let kind = CLASSES.iter().find(|(c, _)| b.is_a(c)).map(|&(_, k)| k).unwrap_or_else(|| {
                    if REACTIVE.iter().any(|m| b.overrides(m)) { Kind::Unmodelled } else { Kind::Plain }
                });
                let mut handles = [None; PROPS];
                for &(p, name) in PROP_NAMES {
                    if let Some(i) = b.prop_index(name) {
                        handles[p as usize] =
                            Some(Handle { index: i as u8, stride: b.strides[i], count: b.props[i].1.len() as u32 });
                    }
                }
                BlockFacts { kind, offset: crate::offset::offset_type(b), first: b.first_state, handles }
            })
            .collect();
        let id = |name: &str| data.block_index(name).unwrap_or(u32::MAX);
        let state = |name: &str| data.block(name).map(|b| b.default_state).unwrap_or(0);
        Table {
            facts,
            air: state("minecraft:air"),
            void_air: state("minecraft:void_air"),
            wire: id("minecraft:redstone_wire"),
            repeater: id("minecraft:repeater"),
            comparator: id("minecraft:comparator"),
            redstone_block: id("minecraft:redstone_block"),
            piston: id("minecraft:piston"),
            sticky_piston: id("minecraft:sticky_piston"),
            piston_head: id("minecraft:piston_head"),
            moving_piston: id("minecraft:moving_piston"),
            slime: id("minecraft:slime_block"),
            honey: id("minecraft:honey_block"),
            hopper: id("minecraft:hopper"),
            observer: id("minecraft:observer"),
            target: id("minecraft:target"),
            water: id("minecraft:water"),
            lava: id("minecraft:lava"),
            stone: id("minecraft:stone"),
            obsidian: id("minecraft:obsidian"),
            cobblestone: id("minecraft:cobblestone"),
            basalt: id("minecraft:basalt"),
            bubble_column: id("minecraft:bubble_column"),
        }
    }
}

/// The game data with fast property access for its states.
pub struct Props {
    pub data: Arc<GameData>,
    pub t: Table,
    /// Each state's fluid.
    pub(crate) fluids: Vec<Option<crate::fluids::Fluid>>,
    /// The other block of each block's item, when there is just one: a wall torch for a torch.
    pub(crate) twins: Vec<Option<u32>>,
}

impl Props {
    pub fn new(data: Arc<GameData>) -> Props {
        let t = Table::new(&data);
        let fluids = data
            .states
            .iter()
            .map(|st| {
                if st.fluid.is_empty() {
                    return None;
                }
                let b = &data.blocks[st.block as usize];
                let level = b
                    .is_a("LiquidBlock")
                    .then(|| b.prop_index("level").and_then(|i| b.props[i].1[st.values[i] as usize].parse().ok()))
                    .flatten();
                crate::fluids::Fluid::parse(&st.fluid, level)
            })
            .collect();
        let mut by_item: std::collections::HashMap<&str, Vec<u32>> = std::collections::HashMap::new();
        for (i, b) in data.blocks.iter().enumerate().filter(|(_, b)| b.item != "minecraft:air") {
            by_item.entry(&b.item).or_default().push(i as u32);
        }
        let twin = |(i, b): (usize, &rdk_core::data::BlockInfo)| match by_item.get(b.item.as_str())?[..] {
            [a, b] => Some(if a == i as u32 { b } else { a }),
            _ => None,
        };
        let twins = data.blocks.iter().enumerate().map(twin).collect();
        Props { data, t, fluids, twins }
    }

    pub fn block(&self, s: StateId) -> u32 {
        self.data.states[s as usize].block
    }

    pub fn kind(&self, s: StateId) -> Kind {
        self.t.facts[self.block(s) as usize].kind
    }

    /// The block's `OffsetType`.
    pub fn offset(&self, s: StateId) -> crate::offset::Offset {
        self.t.facts[self.block(s) as usize].offset
    }

    pub fn is(&self, s: StateId, block: u32) -> bool {
        self.block(s) == block
    }

    pub fn has_flag(&self, s: StateId, f: u32) -> bool {
        self.data.states[s as usize].flags & f != 0
    }

    pub fn is_air(&self, s: StateId) -> bool {
        self.has_flag(s, flags::AIR)
    }

    pub fn default_of(&self, block: u32) -> StateId {
        self.data.blocks[block as usize].default_state
    }

    pub fn info(&self, s: StateId) -> &rdk_core::data::BlockInfo {
        self.data.block_of(s)
    }

    fn handle(&self, s: StateId, p: P) -> Option<(Handle, StateId)> {
        let f = &self.t.facts[self.block(s) as usize];
        f.handles[p as usize].map(|h| (h, f.first))
    }

    pub fn has(&self, s: StateId, p: P) -> bool {
        self.handle(s, p).is_some()
    }

    /// The index of the property's value in the block's value list.
    pub fn index(&self, s: StateId, p: P) -> u32 {
        let (h, first) = self.handle(s, p).unwrap_or_else(|| panic!("{} has no {p:?}", self.data.name(s)));
        ((s - first) / h.stride) % h.count
    }

    pub fn with_index(&self, s: StateId, p: P, v: u32) -> StateId {
        let (h, first) = self.handle(s, p).unwrap_or_else(|| panic!("{} has no {p:?}", self.data.name(s)));
        let old = ((s - first) / h.stride) % h.count;
        s - old * h.stride + v * h.stride
    }

    pub fn text(&self, s: StateId, p: P) -> &str {
        let (h, _) = self.handle(s, p).unwrap();
        let b = &self.data.blocks[self.block(s) as usize];
        &b.props[h.index as usize].1[self.index(s, p) as usize]
    }

    pub fn with_text(&self, s: StateId, p: P, v: &str) -> StateId {
        let (h, _) = self.handle(s, p).unwrap();
        let b = &self.data.blocks[self.block(s) as usize];
        let i =
            b.props[h.index as usize].1.iter().position(|x| x == v).unwrap_or_else(|| panic!("no value {v} for {p:?}"));
        self.with_index(s, p, i as u32)
    }

    pub fn int(&self, s: StateId, p: P) -> i32 {
        self.text(s, p).parse().unwrap_or(0)
    }

    pub fn with_int(&self, s: StateId, p: P, v: i32) -> StateId {
        self.with_text(s, p, &v.to_string())
    }

    pub fn flag(&self, s: StateId, p: P) -> bool {
        self.text(s, p) == "true"
    }

    pub fn with_flag(&self, s: StateId, p: P, v: bool) -> StateId {
        self.with_text(s, p, if v { "true" } else { "false" })
    }

    pub fn dir(&self, s: StateId, p: P) -> Dir {
        Dir::parse(self.text(s, p)).expect("direction property")
    }

    pub fn with_dir(&self, s: StateId, p: P, d: Dir) -> StateId {
        self.with_text(s, p, d.name())
    }

    /// The next value, wrapping, as `BlockState.cycle`.
    pub fn cycle(&self, s: StateId, p: P) -> StateId {
        let (h, _) = self.handle(s, p).unwrap();
        self.with_index(s, p, (self.index(s, p) + 1) % h.count)
    }
}

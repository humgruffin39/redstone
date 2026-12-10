//! How much of the game the simulator copies: every behaviour method a block class overrides
//! (as the game data's `declared` lists them), marked copied or not, with what sets it off; the
//! block entities that tick; and the entity types. What is not marked copied here is missing.

use rdk_core::data::GameData;
use std::collections::BTreeMap;

/// What sets a behaviour method off in the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cause {
    /// Blocks changing, signals, scheduled ticks and block events: what a machine runs on.
    World,
    /// An entity standing in, on or falling onto the block, or a projectile hitting it.
    Entities,
    /// An explosion.
    Explosions,
    /// A player using, hitting, placing or breaking the block.
    Players,
    /// A random tick or the weather.
    Chance,
}

/// Methods that only draw, sound, light or give the data its tables, by what the data holds
/// for them or why they do not matter to a machine.
const UNSEEN: &[(&str, &str)] = &[
    ("createBlockStateDefinition", "the data lists every state"),
    ("getShape", "the data holds the shapes"),
    ("getCollisionShape", "the data holds the shapes"),
    ("getBlockSupportShape", "the data holds the support faces"),
    ("getInteractionShape", "only a player's aim"),
    ("isCollisionShapeFullBlock", "the data holds the shapes"),
    ("getOcclusionShape", "light and drawing"),
    ("useShapeForLightOcclusion", "light"),
    ("propagatesSkylightDown", "light"),
    ("getLightDampening", "light"),
    ("getFluidState", "the data holds each state's fluid"),
    ("getExplosionResistance", "the data holds the resistance"),
    ("isRandomlyTicking", "the data marks random ticking"),
    ("rotate", "rotating a schematic, not running it"),
    ("mirror", "mirroring a schematic, not running it"),
    ("isPathfindable", "how mobs plan their way"),
    ("getMenuProvider", "a player's screen"),
    ("getCloneItemStack", "a player's pick"),
    ("isPossibleToRespawnInThis", "a player's respawn"),
    ("animateTick", "drawing"),
    ("skipRendering", "drawing"),
    ("getVisualShape", "drawing"),
    ("getSeed", "drawing"),
    ("getShadeBrightness", "drawing"),
    ("getRenderShape", "drawing"),
    ("spawnDestroyParticles", "drawing"),
    ("spawnDestroyByEntityParticles", "drawing"),
    ("getSoundType", "sound"),
    // `ServerLevel.tickPrecipitation` calls it only while it rains; the simulator's weather is
    // always clear, and the draws before it are taken in `chance.rs`.
    ("handlePrecipitation", "rain and snow, and the simulator's weather is always clear"),
];

/// What sets off each method that matters.
pub fn cause(method: &str) -> Option<Cause> {
    if UNSEEN.iter().any(|(m, _)| *m == method) {
        return None;
    }
    Some(match method {
        "entityInside" | "stepOn" | "fallOn" | "bounceOn" | "onProjectileHit" | "getEntityInsideCollisionShape" => {
            Cause::Entities
        }
        "onExplosionHit" | "wasExploded" | "dropFromExplosion" => Cause::Explosions,
        "useWithoutItem" | "useItemOn" | "attack" | "playerWillDestroy" | "playerDestroy" | "getStateForPlacement"
        | "setPlacedBy" | "canBeReplaced" | "destroy" => Cause::Players,
        "randomTick" | "handlePrecipitation" => Cause::Chance,
        _ => Cause::World,
    })
}

/// How far the simulator copies a method.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Copy {
    Copied,
    /// Copied in part: for the entities the simulator has, items, falling blocks and minecarts, but
    /// not for mobs; or, for a player's click, with what the simulator lacks (screens, the player's
    /// inventory, mobs, loot) noted.
    ForItems,
    /// Its answer depends on the state alone, which the data already holds.
    FromData,
    Missing,
}

/// The block classes and methods the simulator copies: each class, then its methods. A method
/// marked `~` is copied in part: only for the entities the simulator has, items, falling blocks and
/// minecarts, or with the rest noted.
const COPIED: &[(&str, &str)] = &[
    (
        "RedstoneWireBlock",
        "affectNeighborsAfterRemoval canSurvive getDirectSignal getSignal getStateForPlacement isSignalSource \
         neighborChanged onPlace ownSignal shouldRedstoneWireConnectTo updateShape updateIndirectNeighbourShapes \
         useWithoutItem",
    ),
    ("RepeaterBlock", "getStateForPlacement shouldRedstoneWireConnectTo updateShape useWithoutItem"),
    ("ComparatorBlock", "tick triggerEvent updateShape useWithoutItem"),
    (
        "DiodeBlock",
        "affectNeighborsAfterRemoval canSurvive getDirectSignal getSignal getStateForPlacement isSignalSource \
         neighborChanged onPlace ownSignal setPlacedBy tick",
    ),
    (
        "RedstoneTorchBlock",
        "affectNeighborsAfterRemoval getDirectSignal getSignal isSignalSource neighborChanged onPlace ownSignal tick",
    ),
    ("RedstoneWallTorchBlock", "canSurvive getSignal getStateForPlacement updateShape"),
    ("BaseTorchBlock", "canSurvive updateShape"),
    ("WallTorchBlock", "canSurvive getStateForPlacement updateShape"),
    ("LeverBlock", "affectNeighborsAfterRemoval getDirectSignal isSignalSource ownSignal useWithoutItem"),
    ("ButtonBlock", "affectNeighborsAfterRemoval entityInside getDirectSignal isSignalSource ownSignal tick useWithoutItem"),
    ("FaceAttachedHorizontalDirectionalBlock", "canSurvive getStateForPlacement updateShape"),
    (
        "BasePressurePlateBlock",
        "affectNeighborsAfterRemoval canSurvive ~entityInside getDirectSignal isSignalSource ownSignal tick updateShape",
    ),
    ("RedstoneLampBlock", "getStateForPlacement neighborChanged tick"),
    (
        "ObserverBlock",
        "affectNeighborsAfterRemoval getDirectSignal getSignal getStateForPlacement isSignalSource onPlace ownSignal \
         shouldRedstoneWireConnectTo tick updateShape",
    ),
    ("PistonBaseBlock", "getStateForPlacement neighborChanged onPlace setPlacedBy triggerEvent"),
    ("PistonHeadBlock", "affectNeighborsAfterRemoval canSurvive neighborChanged updateShape"),
    ("TargetBlock", "isSignalSource onPlace ownSignal tick"),
    ("NoteBlock", "getStateForPlacement neighborChanged triggerEvent updateShape useWithoutItem"),
    ("DoorBlock", "canSurvive getStateForPlacement neighborChanged setPlacedBy updateShape useWithoutItem"),
    ("TrapDoorBlock", "getStateForPlacement neighborChanged updateShape useWithoutItem"),
    ("FenceGateBlock", "getStateForPlacement neighborChanged updateShape useWithoutItem"),
    (
        "HopperBlock",
        "affectNeighborsAfterRemoval ~entityInside getAnalogOutputSignal getStateForPlacement hasAnalogOutputSignal \
         neighborChanged onPlace",
    ),
    (
        "CrafterBlock",
        "affectNeighborsAfterRemoval getAnalogOutputSignal getStateForPlacement hasAnalogOutputSignal neighborChanged \
         tick",
    ),
    (
        "DispenserBlock",
        "affectNeighborsAfterRemoval getAnalogOutputSignal getStateForPlacement hasAnalogOutputSignal neighborChanged \
         tick",
    ),
    ("CopperBulbBlock", "getAnalogOutputSignal hasAnalogOutputSignal neighborChanged onPlace"),
    ("BaseRailBlock", "affectNeighborsAfterRemoval canSurvive getStateForPlacement neighborChanged onPlace updateShape"),
    ("DetectorRailBlock", "getDirectSignal isSignalSource onPlace ownSignal tick"),
    ("TntBlock", "neighborChanged onPlace"),
    ("DaylightDetectorBlock", "isSignalSource ownSignal useWithoutItem"),
    ("CarpetBlock", "canSurvive updateShape"),
    ("LiquidBlock", "neighborChanged onPlace randomTick tick updateShape"),
    ("FenceBlock", "getStateForPlacement updateShape"),
    ("IronBarsBlock", "getStateForPlacement updateShape"),
    ("WallBlock", "getStateForPlacement updateShape"),
    ("StairBlock", "getStateForPlacement updateShape"),
    ("ChestBlock", "affectNeighborsAfterRemoval getAnalogOutputSignal hasAnalogOutputSignal updateShape"),
    ("SnowyBlock", "updateShape"),
    ("ConcretePowderBlock", "getStateForPlacement updateShape"),
    ("CarvedPumpkinBlock", "onPlace"),
    ("ComposterBlock", "onPlace tick"),
    ("ScaffoldingBlock", "canSurvive onPlace tick updateShape"),
    ("AbstractSkullBlock", "neighborChanged"),
    (
        "ShelfBlock",
        "affectNeighborsAfterRemoval getAnalogOutputSignal hasAnalogOutputSignal neighborChanged onPlace updateShape",
    ),
    ("BubbleColumnBlock", "canSurvive ~entityInside tick updateShape"),
    ("FallingBlock", "onPlace tick updateShape"),
    ("WallSignBlock", "canSurvive updateShape"),
    ("StandingSignBlock", "canSurvive updateShape"),
    ("CakeBlock", "canSurvive updateShape"),
    ("TripWireHookBlock", "affectNeighborsAfterRemoval canSurvive setPlacedBy tick updateShape"),
    ("TripWireBlock", "affectNeighborsAfterRemoval ~entityInside getEntityInsideCollisionShape onPlace tick updateShape"),
    ("BaseCoralWallFanBlock", "canSurvive updateShape"),
    ("BaseCoralPlantTypeBlock", "canSurvive updateShape"),
    ("LanternBlock", "canSurvive updateShape"),
    ("SnowLayerBlock", "canSurvive updateShape"),
    ("VegetationBlock", "canSurvive mayPlaceOn updateShape"),
    ("CropBlock", "canSurvive ~entityInside mayPlaceOn"),
    ("PitcherCropBlock", "canSurvive mayPlaceOn updateShape"),
    ("TallSeagrassBlock", "canSurvive mayPlaceOn"),
    ("FrogspawnBlock", "canSurvive mayPlaceOn updateShape"),
    ("SeagrassBlock", "mayPlaceOn updateShape"),
    ("MangrovePropaguleBlock", "canSurvive mayPlaceOn updateShape"),
    ("SeaPickleBlock", "canSurvive mayPlaceOn updateShape"),
    ("AttachedStemBlock", "mayPlaceOn updateShape"),
    ("StemBlock", "mayPlaceOn"),
    ("AzaleaBlock", "mayPlaceOn"),
    ("CactusFlowerBlock", "mayPlaceOn"),
    ("DryVegetationBlock", "mayPlaceOn"),
    ("LilyPadBlock", "~entityInside mayPlaceOn"),
    ("NetherFungusBlock", "mayPlaceOn"),
    ("NetherRootsBlock", "mayPlaceOn"),
    ("NetherSproutsBlock", "mayPlaceOn"),
    ("NetherWartBlock", "mayPlaceOn"),
    ("WitherRoseBlock", "~entityInside mayPlaceOn"),
    ("SmallDripleafBlock", "canSurvive getMaxVerticalOffset mayPlaceOn updateShape"),
    ("AmethystClusterBlock", "canSurvive updateShape"),
    ("ShelfMushroomBlock", "canSurvive updateShape"),
    ("CocoaBlock", "canSurvive updateShape"),
    ("SporeBlossomBlock", "canSurvive updateShape"),
    ("HangingRootsBlock", "canSurvive updateShape"),
    ("LeafLitterBlock", "canSurvive"),
    ("GrindstoneBlock", "canSurvive"),
    ("CandleBlock", "canSurvive"),
    ("FlowerPotBlock", "updateShape"),
    ("HugeMushroomBlock", "updateShape"),
    ("GrowingPlantBlock", "canAttachTo canSurvive tick"),
    ("KelpBlock", "canAttachTo"),
    ("KelpPlantBlock", "canAttachTo"),
    ("LadderBlock", "canAttachTo canSurvive updateShape"),
    ("MultifaceBlock", "canAttachTo canSurvive updateShape"),
    ("WallHangingSignBlock", "canAttachTo updateShape"),
    ("SoulFireBlock", "canSurvive updateShape"),
    ("FireBlock", "canSurvive getStateForPlacement onPlace tick updateShape"),
    ("BaseFireBlock", "~entityInside onPlace"),
    ("FarmlandBlock", "canSurvive tick updateShape"),
    ("CactusBlock", "canSurvive ~entityInside tick updateShape"),
    ("GrowingPlantHeadBlock", "updateShape"),
    ("GrowingPlantBodyBlock", "updateShape"),
    ("LeavesBlock", "tick updateShape"),
    ("NetherPortalBlock", "updateShape"),
    ("BambooStalkBlock", "canSurvive tick updateShape"),
    ("BambooSaplingBlock", "canSurvive updateShape"),
    ("VineBlock", "canSurvive updateShape"),
    ("AbstractFurnaceBlock", "affectNeighborsAfterRemoval getAnalogOutputSignal hasAnalogOutputSignal"),
    ("BrewingStandBlock", "affectNeighborsAfterRemoval getAnalogOutputSignal hasAnalogOutputSignal"),
    ("BarrelBlock", "affectNeighborsAfterRemoval getAnalogOutputSignal hasAnalogOutputSignal"),
    ("ShulkerBoxBlock", "affectNeighborsAfterRemoval getAnalogOutputSignal hasAnalogOutputSignal"),
    ("ChiseledBookShelfBlock", "getAnalogOutputSignal hasAnalogOutputSignal"),
    ("DecoratedPotBlock", "getAnalogOutputSignal hasAnalogOutputSignal"),
    ("LecternBlock", "getAnalogOutputSignal hasAnalogOutputSignal"),
    ("CommandBlock", "getAnalogOutputSignal hasAnalogOutputSignal"),
    ("SculkSensorBlock", "getAnalogOutputSignal hasAnalogOutputSignal"),
    // sculk, with their vibration tickers in `level::BE_TICKS_COPIED`, and the experience orbs of
    // `spawnAfterBreak`
    ("SculkSensorBlock", "affectNeighborsAfterRemoval onPlace spawnAfterBreak ~stepOn tick"),
    ("SculkShriekerBlock", "spawnAfterBreak ~stepOn tick"),
    ("SculkCatalystBlock", "spawnAfterBreak tick"),
    ("FrostedIceBlock", "neighborChanged onPlace tick"),
    ("SlimeBlock", "~stepOn"),
    ("RedStoneOreBlock", "~stepOn"),
    ("WebBlock", "~entityInside"),
    ("HoneyBlock", "~entityInside"),
    ("PowderSnowBlock", "~entityInside"),
    ("SweetBerryBushBlock", "~entityInside"),
    ("EyeblossomBlock", "~entityInside"),
    ("BellBlock", "canSurvive neighborChanged updateShape"),
    ("SugarCaneBlock", "canSurvive tick updateShape"),
    ("DoublePlantBlock", "canSurvive updateShape"),
    ("CandleCakeBlock", "canSurvive updateShape"),
    ("BannerBlock", "canSurvive updateShape"),
    ("WallBannerBlock", "canSurvive updateShape"),
    ("CeilingHangingSignBlock", "canSurvive updateShape"),
    ("CampfireBlock", "~entityInside updateShape"),
    ("AbstractBedBlock", "updateShape"),
    ("WitherSkullBlock", "setPlacedBy"),
    ("WitherWallSkullBlock", "setPlacedBy"),
    // random ticks
    ("WeatheringCopperBarsBlock", "randomTick"),
    ("WeatheringCopperBulbBlock", "randomTick"),
    ("WeatheringCopperChainBlock", "randomTick"),
    ("WeatheringCopperChestBlock", "randomTick"),
    ("WeatheringCopperDoorBlock", "randomTick"),
    ("WeatheringCopperFullBlock", "randomTick"),
    ("WeatheringCopperGolemStatueBlock", "randomTick"),
    ("WeatheringCopperGrateBlock", "randomTick"),
    ("WeatheringCopperSlabBlock", "randomTick"),
    ("WeatheringCopperStairBlock", "randomTick"),
    ("WeatheringCopperTrapDoorBlock", "randomTick"),
    ("WeatheringLanternBlock", "randomTick"),
    ("WeatheringLightningRodBlock", "randomTick"),
    ("RedStoneOreBlock", "randomTick"),
    ("CactusBlock", "randomTick"),
    ("SugarCaneBlock", "randomTick"),
    ("LeavesBlock", "randomTick"),
    ("FarmlandBlock", "randomTick"),
    ("BuddingAmethystBlock", "randomTick"),
    ("NetherWartBlock", "randomTick"),
    ("CocoaBlock", "randomTick"),
    ("GrowingPlantHeadBlock", "randomTick"),
    ("BeetrootBlock", "randomTick"),
    ("TorchflowerCropBlock", "randomTick"),
    ("CropBlock", "randomTick"),
    ("PitcherCropBlock", "randomTick"),
    ("StemBlock", "randomTick"),
    ("SweetBerryBushBlock", "randomTick"),
    ("BambooSaplingBlock", "randomTick"),
    ("MangrovePropaguleBlock", "randomTick"),
    ("SaplingBlock", "randomTick"),
    ("BambooStalkBlock", "randomTick"),
    ("IceBlock", "randomTick"),
    ("SnowLayerBlock", "randomTick"),
    ("MushroomBlock", "canSurvive mayPlaceOn randomTick"),
    ("NyliumBlock", "randomTick"),
    ("VineBlock", "randomTick"),
    ("ChorusFlowerBlock", "isRandomlyTicking randomTick"),
    ("PointedDripstoneBlock", "randomTick"),
    ("SpeleothemBlock", "randomTick"),
    ("AbstractCauldronBlock", "tick"),
    // nature blocks
    ("BigDripleafBlock", "canSurvive ~entityInside neighborChanged tick updateShape"),
    ("BigDripleafStemBlock", "canSurvive tick updateShape"),
    ("ChorusFlowerBlock", "canSurvive tick updateShape"),
    ("ChorusPlantBlock", "canSurvive tick updateShape"),
    ("HangingMossBlock", "canSurvive tick updateShape"),
    ("MossyCarpetBlock", "canSurvive updateShape"),
    ("PathBlock", "canSurvive tick updateShape"),
    ("SpeleothemBlock", "canSurvive getMaxHorizontalOffset tick updateShape"),
    ("CoralBlock", "tick updateShape"),
    ("CoralPlantBlock", "onPlace tick updateShape"),
    ("CoralFanBlock", "onPlace tick updateShape"),
    ("CoralWallFanBlock", "onPlace tick updateShape"),
    ("FrogspawnBlock", "onPlace tick"),
    ("TurtleEggBlock", "onPlace"),
    ("SnifferEggBlock", "onPlace tick"),
    ("DriedGhastBlock", "tick"),
    ("PotentSulfurBlock", "onPlace triggerEvent updateShape"),
    // block entity blocks
    ("BaseEntityBlock", "triggerEvent"),
    ("JukeboxBlock", "affectNeighborsAfterRemoval getAnalogOutputSignal hasAnalogOutputSignal isSignalSource ownSignal"),
    ("LightningRodBlock", "affectNeighborsAfterRemoval onPlace tick"),
    ("SpongeBlock", "neighborChanged onPlace"),
    ("WetSpongeBlock", "onPlace"),
    ("LecternBlock", "affectNeighborsAfterRemoval tick"),
    ("ChiseledBookShelfBlock", "affectNeighborsAfterRemoval"),
    ("DecoratedPotBlock", "affectNeighborsAfterRemoval"),
    (
        "CreakingHeartBlock",
        "affectNeighborsAfterRemoval getAnalogOutputSignal hasAnalogOutputSignal tick updateShape",
    ),
    ("CommandBlock", "neighborChanged tick"),
    // Their power; what a triggered test block or a saving or loading structure block does
    // beside it is noted.
    ("TestBlock", "neighborChanged ownSignal tick"),
    ("StructureBlock", "neighborChanged"),
    ("CopperChestBlock", "shouldChangedStateKeepBlockEntity updateShape"),
    ("CopperGolemStatueBlock", "affectNeighborsAfterRemoval shouldChangedStateKeepBlockEntity"),
    ("BeehiveBlock", "updateShape"),
    ("BrushableBlock", "onPlace tick updateShape"),
    ("ChestBlock", "tick"),
    ("BarrelBlock", "tick"),
    ("EnderChestBlock", "tick"),
    // falling blocks
    ("FarmlandBlock", "~fallOn"),
    ("HayBlock", "~fallOn"),
    ("HoneyBlock", "~fallOn"),
    ("PointedDripstoneBlock", "~fallOn"),
    ("PowderSnowBlock", "~fallOn"),
    ("SlimeBlock", "~fallOn"),
    ("TurtleEggBlock", "~fallOn ~stepOn"),
    // portals, cauldrons and the rest that entities meet
    ("NetherPortalBlock", "~entityInside"),
    ("EndPortalBlock", "~entityInside getEntityInsideCollisionShape"),
    ("EndGatewayBlock", "~entityInside"),
    ("LavaCauldronBlock", "~entityInside getEntityInsideCollisionShape"),
    ("LayeredCauldronBlock", "~entityInside getEntityInsideCollisionShape"),
    ("PowderSnowBlock", "getEntityInsideCollisionShape"),
    ("FrogspawnBlock", "~entityInside"),
    ("PitcherCropBlock", "~entityInside"),
    ("MagmaBlock", "~stepOn"),
    ("ShelfMushroomBlock", "~bounceOn"),
    // placement and use
    ("AbstractBedBlock", "getStateForPlacement setPlacedBy"),
    ("AbstractFurnaceBlock", "getStateForPlacement"),
    ("AmethystClusterBlock", "getStateForPlacement"),
    ("AnvilBlock", "getStateForPlacement"),
    ("BambooStalkBlock", "getStateForPlacement"),
    ("BannerBlock", "getStateForPlacement"),
    ("BarrelBlock", "getStateForPlacement"),
    ("BarrierBlock", "getStateForPlacement"),
    ("BaseCoralPlantTypeBlock", "getStateForPlacement"),
    ("BaseCoralWallFanBlock", "getStateForPlacement"),
    ("BaseFireBlock", "getStateForPlacement"),
    ("BeehiveBlock", "getStateForPlacement"),
    ("BellBlock", "getStateForPlacement useWithoutItem"),
    ("BigDripleafBlock", "getStateForPlacement"),
    ("CakeBlock", "useWithoutItem"),
    ("CalibratedSculkSensorBlock", "getStateForPlacement"),
    ("CampfireBlock", "getStateForPlacement"),
    ("CandleBlock", "canBeReplaced getStateForPlacement"),
    ("CandleCakeBlock", "useWithoutItem"),
    ("CarvedPumpkinBlock", "getStateForPlacement"),
    ("CaveVinesBlock", "useWithoutItem"),
    ("CaveVinesPlantBlock", "useWithoutItem"),
    ("CeilingHangingSignBlock", "getStateForPlacement"),
    ("ChainBlock", "getStateForPlacement"),
    ("ChestBlock", "getStateForPlacement"),
    ("ChiseledBookShelfBlock", "getStateForPlacement useWithoutItem"),
    ("ChorusPlantBlock", "getStateForPlacement"),
    ("CocoaBlock", "getStateForPlacement"),
    ("CommandBlock", "getStateForPlacement"),
    ("ComposterBlock", "useWithoutItem"),
    ("ConduitBlock", "getStateForPlacement"),
    ("CopperChestBlock", "getStateForPlacement"),
    ("CopperGolemStatueBlock", "getStateForPlacement"),
    ("CoralBlock", "getStateForPlacement"),
    ("CrafterBlock", "setPlacedBy"),
    ("CreakingHeartBlock", "getStateForPlacement"),
    ("DecoratedPotBlock", "getStateForPlacement useWithoutItem"),
    ("DoublePlantBlock", "getStateForPlacement setPlacedBy"),
    ("DragonEggBlock", "useWithoutItem"),
    ("DriedGhastBlock", "getStateForPlacement setPlacedBy"),
    ("EndGatewayBlock", "canBeReplaced"),
    ("EndPortalBlock", "canBeReplaced"),
    ("EndPortalFrameBlock", "getStateForPlacement"),
    ("EndRodBlock", "getStateForPlacement"),
    ("EnderChestBlock", "getStateForPlacement"),
    ("FarmlandBlock", "getStateForPlacement"),
    ("FenceBlock", "useWithoutItem"),
    ("FlowerBedBlock", "canBeReplaced getStateForPlacement"),
    ("FlowerPotBlock", "useWithoutItem"),
    ("GlazedTerracottaBlock", "getStateForPlacement"),
    ("GrowingPlantBlock", "getStateForPlacement"),
    ("GrowingPlantBodyBlock", "canBeReplaced"),
    ("GrowingPlantHeadBlock", "getStateForPlacement"),
    ("HangingRootsBlock", "getStateForPlacement"),
    ("HeavyCoreBlock", "getStateForPlacement"),
    ("HugeMushroomBlock", "getStateForPlacement"),
    ("InfestedRotatedPillarBlock", "getStateForPlacement"),
    ("JigsawBlock", "getStateForPlacement"),
    ("JukeboxBlock", "setPlacedBy useWithoutItem"),
    ("KelpBlock", "getStateForPlacement"),
    ("LadderBlock", "getStateForPlacement"),
    ("LanternBlock", "getStateForPlacement"),
    ("LeafLitterBlock", "canBeReplaced getStateForPlacement"),
    ("LeavesBlock", "getStateForPlacement"),
    ("LecternBlock", "getStateForPlacement"),
    ("LightBlock", "useWithoutItem"),
    ("LightningRodBlock", "getStateForPlacement"),
    ("LoomBlock", "getStateForPlacement"),
    ("MangrovePropaguleBlock", "getStateForPlacement"),
    ("MangroveRootsBlock", "getStateForPlacement"),
    ("MossyCarpetBlock", "getStateForPlacement setPlacedBy"),
    ("MovingPistonBlock", "useWithoutItem"),
    ("MultifaceBlock", "canBeReplaced getStateForPlacement"),
    ("PathBlock", "canSurvive getStateForPlacement"),
    ("PitcherCropBlock", "canBeReplaced getStateForPlacement setPlacedBy"),
    ("PotentSulfurBlock", "getStateForPlacement"),
    ("RespawnAnchorBlock", "useWithoutItem"),
    ("RotatedPillarBlock", "getStateForPlacement"),
    ("ScaffoldingBlock", "canBeReplaced getStateForPlacement"),
    ("SculkSensorBlock", "getStateForPlacement"),
    ("SculkShriekerBlock", "getStateForPlacement"),
    ("SeaPickleBlock", "canBeReplaced getStateForPlacement"),
    ("SeagrassBlock", "getStateForPlacement"),
    ("ShelfBlock", "getStateForPlacement"),
    ("ShelfMushroomBlock", "getStateForPlacement"),
    ("ShulkerBoxBlock", "getStateForPlacement"),
    ("SkullBlock", "getStateForPlacement"),
    ("SlabBlock", "canBeReplaced getStateForPlacement"),
    ("SmallDripleafBlock", "getStateForPlacement setPlacedBy"),
    ("SnowLayerBlock", "canBeReplaced getStateForPlacement"),
    ("SnowyBlock", "getStateForPlacement"),
    ("SpeleothemBlock", "getStateForPlacement"),
    ("StandingSignBlock", "getStateForPlacement"),
    ("StonecutterBlock", "getStateForPlacement"),
    ("SweetBerryBushBlock", "useWithoutItem"),
    ("TallSeagrassBlock", "getStateForPlacement"),
    ("TestBlock", "getStateForPlacement"),
    ("TripWireBlock", "getStateForPlacement"),
    ("TripWireHookBlock", "getStateForPlacement"),
    ("TurtleEggBlock", "canBeReplaced getStateForPlacement"),
    ("VaultBlock", "getStateForPlacement"),
    ("VineBlock", "canBeReplaced getStateForPlacement"),
    ("WallBannerBlock", "getStateForPlacement"),
    ("WallHangingSignBlock", "getStateForPlacement"),
    ("WallSignBlock", "getStateForPlacement"),
    ("WallSkullBlock", "getStateForPlacement"),
    ("WaterloggedTransparentBlock", "getStateForPlacement"),
    // time of day. `DaylightDetectorBlock`'s ticker is in `level::BE_TICKS_COPIED`; its
    // `useWithoutItem` and `CreakingHeartBlock`'s `tick` and `getStateForPlacement`, listed above,
    // read the clock. The creaking heart's block entity ticker draws from the level's generator
    // and is left out.
    ("EyeblossomBlock", "randomTick tick"),
    ("FlowerPotBlock", "isRandomlyTicking randomTick"),
    ("TurtleEggBlock", "randomTick"),
    ("DriedGhastBlock", "randomTick"),
    ("NetherPortalBlock", "randomTick"),
    ("SpreadingSnowyBlock", "randomTick"),
    // minecarts
    ("DetectorRailBlock", "entityInside getAnalogOutputSignal hasAnalogOutputSignal"),
    // projectiles
    ("TargetBlock", "onProjectileHit"),
    ("BellBlock", "onProjectileHit"),
    ("CampfireBlock", "onProjectileHit"),
    ("AbstractCandleBlock", "onProjectileHit"),
    ("AmethystBlock", "onProjectileHit"),
    ("SpeleothemBlock", "onProjectileHit"),
    ("BigDripleafBlock", "onProjectileHit"),
    ("DecoratedPotBlock", "onProjectileHit"),
    ("ChorusFlowerBlock", "onProjectileHit"),
    ("TntBlock", "onProjectileHit"),
    // explosions
    ("TntBlock", "dropFromExplosion wasExploded"),
    ("AbstractCandleBlock", "onExplosionHit"),
    ("BeehiveBlock", "onExplosionHit"),
    ("BellBlock", "onExplosionHit"),
    ("ButtonBlock", "onExplosionHit"),
    ("CreakingHeartBlock", "onExplosionHit"),
    ("DoorBlock", "onExplosionHit"),
    ("FenceGateBlock", "onExplosionHit"),
    ("LeverBlock", "onExplosionHit"),
    ("TrapDoorBlock", "onExplosionHit"),
    // breaking: experience orbs, and the silverfish let out
    ("DropExperienceBlock", "spawnAfterBreak"),
    ("RedStoneOreBlock", "spawnAfterBreak"),
    ("SpawnerBlock", "spawnAfterBreak"),
    ("InfestedBlock", "spawnAfterBreak"),
    // drops (`loot`): the block's loot table from the game data, and the classes that change it
    ("BeehiveBlock", "getDrops"),
    ("DecoratedPotBlock", "getDrops"),
    ("LiquidBlock", "getDrops"),
    ("MovingPistonBlock", "getDrops"),
    ("ShulkerBoxBlock", "getDrops"),
    // players: using with an item (`held`), using (`using`), breaking and hitting (`breaking`).
    // Screens the bench player opens change nothing; a real player's open screen would also open a
    // chest's, barrel's or shulker box's lid, which is noted.
    ("AbstractBedBlock", "playerWillDestroy ~useWithoutItem"),
    ("AbstractCauldronBlock", "useItemOn"),
    ("AbstractFurnaceBlock", "useWithoutItem"),
    ("AnvilBlock", "useWithoutItem"),
    ("BarrelBlock", "~useWithoutItem"),
    ("BaseFireBlock", "playerWillDestroy"),
    ("BeaconBlock", "useWithoutItem"),
    ("BeehiveBlock", "~playerDestroy ~playerWillDestroy ~useItemOn"),
    ("BrewingStandBlock", "useWithoutItem"),
    ("CakeBlock", "useItemOn"),
    ("CampfireBlock", "~useItemOn"),
    ("CandleBlock", "useItemOn"),
    ("CandleCakeBlock", "useItemOn"),
    ("CartographyTableBlock", "useWithoutItem"),
    ("CeilingHangingSignBlock", "~useItemOn"),
    ("ChestBlock", "~useWithoutItem"),
    ("ChiseledBookShelfBlock", "useItemOn"),
    ("CommandBlock", "setPlacedBy ~useWithoutItem"),
    ("ComposterBlock", "useItemOn"),
    ("CopperGolemStatueBlock", "useItemOn"),
    ("CrafterBlock", "useWithoutItem"),
    ("CraftingTableBlock", "useWithoutItem"),
    ("CreakingHeartBlock", "~playerWillDestroy"),
    ("DecoratedPotBlock", "playerWillDestroy useItemOn"),
    ("DispenserBlock", "useWithoutItem"),
    ("DoorBlock", "playerWillDestroy"),
    ("DoublePlantBlock", "playerDestroy playerWillDestroy"),
    ("DragonEggBlock", "attack"),
    ("EnchantingTableBlock", "useWithoutItem"),
    ("EnderChestBlock", "~useWithoutItem"),
    ("FlowerPotBlock", "useItemOn"),
    ("GrindstoneBlock", "useWithoutItem"),
    ("HopperBlock", "useWithoutItem"),
    ("IceBlock", "playerDestroy"),
    ("JigsawBlock", "~useWithoutItem"),
    ("JukeboxBlock", "useItemOn"),
    ("LecternBlock", "useItemOn useWithoutItem"),
    ("LoomBlock", "useWithoutItem"),
    ("MovingPistonBlock", "destroy"),
    ("NoteBlock", "attack useItemOn"),
    ("PistonHeadBlock", "playerWillDestroy"),
    ("PumpkinBlock", "useItemOn"),
    ("RedStoneOreBlock", "attack useItemOn"),
    ("RespawnAnchorBlock", "useItemOn"),
    ("ShelfBlock", "~useItemOn"),
    ("ShulkerBoxBlock", "~playerWillDestroy ~useWithoutItem"),
    ("SignBlock", "~setPlacedBy ~useItemOn ~useWithoutItem"),
    ("SmithingTableBlock", "useWithoutItem"),
    ("StonecutterBlock", "useWithoutItem"),
    ("StructureBlock", "setPlacedBy ~useWithoutItem"),
    ("SweetBerryBushBlock", "useItemOn"),
    ("TestBlock", "~useWithoutItem"),
    ("TestInstanceBlock", "~useWithoutItem"),
    ("TntBlock", "playerWillDestroy useItemOn"),
    ("TripWireBlock", "playerWillDestroy"),
    ("TurtleEggBlock", "playerDestroy"),
    ("VaultBlock", "~useItemOn"),
    ("WallHangingSignBlock", "~useItemOn"),
    ("WeatheringCopperGolemStatueBlock", "~useItemOn"),
];

/// Signal and comparator methods whose answer the data holds when it depends on the state alone:
/// the data marks an answer it could not get without a world as unknown.
const SIGNALS: &[&str] = &["getSignal", "getDirectSignal", "isSignalSource", "ownSignal"];

/// One line of the list: a block class's method, how it is copied, and the blocks that run it.
#[derive(Clone, Debug)]
pub struct Line {
    pub class: String,
    pub method: String,
    pub cause: Cause,
    pub copy: Copy,
    pub blocks: Vec<String>,
}

fn copied(class: &str, method: &str) -> Option<Copy> {
    // Shapes that only schedule the water inside them.
    if method == "updateShape" && crate::survive::WATER_ONLY.contains(&class) {
        return Some(Copy::Copied);
    }
    // A class may have more than one entry, each listing some of its methods.
    let mut ms = COPIED.iter().filter(|(c, _)| *c == class).flat_map(|(_, ms)| ms.split_whitespace());
    ms.find_map(|m| match m.strip_prefix('~') {
        Some(m) if m == method => Some(Copy::ForItems),
        None if m == method => Some(Copy::Copied),
        _ => None,
    })
}

/// Every behaviour method the game's blocks override, with how far the simulator copies it.
pub fn block_lines(data: &GameData) -> Vec<Line> {
    let mut by: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for b in &data.blocks {
        for (m, c) in &b.declared {
            let Some(c) = c.as_str() else { continue };
            by.entry((c.to_string(), m.clone())).or_default().push(b.id.clone());
        }
    }
    let mut out = Vec::new();
    for ((class, method), blocks) in by {
        let Some(cause) = cause(&method) else { continue };
        let copy = copied(&class, &method).unwrap_or_else(|| {
            let known = |f: &dyn Fn(&rdk_core::data::StateInfo) -> bool| {
                blocks.iter().all(|id| {
                    data.block_index(id).is_some_and(|i| {
                        let b = &data.blocks[i as usize];
                        (b.first_state..b.first_state + b.state_count).all(|s| f(data.state(s)))
                    })
                })
            };
            if method.contains("Analog") && known(&|s| s.analog >= 0)
                || SIGNALS.contains(&method.as_str()) && known(&|s| s.weak.is_some() && s.strong.is_some())
            {
                Copy::FromData
            } else {
                Copy::Missing
            }
        });
        out.push(Line { class, method, cause, copy, blocks });
    }
    out
}

/// Every ticking block entity's block class, whether the simulator ticks it the game's way.
pub fn ticker_lines(data: &GameData) -> Vec<(String, bool, Vec<String>)> {
    let ticks = |c: &str| crate::level::BE_TICKS_COPIED.contains(&c);
    let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for b in data.blocks.iter().filter(|b| b.ticker) {
        let class = b.classes.first().cloned().unwrap_or_default();
        by.entry(class).or_default().push(b.id.clone());
    }
    by.into_iter()
        .map(|(c, ids)| {
            let ok = ticks(&c) || data.block_index(&ids[0]).is_some_and(|i| {
                data.blocks[i as usize].classes.iter().any(|k| ticks(k))
            });
            (c, ok, ids)
        })
        .collect()
}

/// Every entity type, whether the simulator has it.
pub fn entity_lines(data: &GameData) -> Vec<(String, Copy)> {
    data.entities
        .iter()
        .map(|(id, _)| {
            let have = id == "minecraft:item"
                || id == "minecraft:tnt"
                || id == "minecraft:falling_block"
                || crate::minecart::CartKind::from_id(id).is_some()
                || crate::boat::is_boat(id)
                || matches!(
                    id.as_str(),
                    "minecraft:item_frame"
                        | "minecraft:glow_item_frame"
                        | "minecraft:painting"
                        | "minecraft:leash_knot"
                        | "minecraft:cushion"
                        | "minecraft:armor_stand"
                        | "minecraft:mannequin"
                        | "minecraft:player"
                )
                || crate::projectile::COPIED_TYPES.contains(&id.as_str())
                || crate::still::COPIED_TYPES.contains(&id.as_str())
                || crate::mob::kinds::COPIED.contains(&id.as_str());
            (id.clone(), if have { Copy::Copied } else { Copy::Missing })
        })
        .collect()
}

/// Entries of the copied list that name no class and method the game's blocks have: a misspelt
/// or renamed one, which would hide a method as copied.
pub fn stale_entries(data: &GameData) -> Vec<String> {
    let mut have = std::collections::HashSet::new();
    for b in &data.blocks {
        for (m, c) in &b.declared {
            if let Some(c) = c.as_str() {
                have.insert((c.to_string(), m.clone()));
            }
        }
    }
    let mut out = Vec::new();
    for (c, ms) in COPIED {
        for m in ms.split_whitespace() {
            let m = m.trim_start_matches('~');
            if !have.contains(&(c.to_string(), m.to_string())) {
                out.push(format!("{c}.{m}"));
            }
        }
    }
    out
}

/// The list as text: totals by cause, then each missing method with the blocks that run it.
pub fn report(data: &GameData) -> String {
    use std::fmt::Write;
    let lines = block_lines(data);
    let mut out = String::new();
    let causes = [Cause::World, Cause::Entities, Cause::Explosions, Cause::Players, Cause::Chance];
    for cause in causes {
        let here: Vec<&Line> = lines.iter().filter(|l| l.cause == cause).collect();
        let count = |c: Copy| here.iter().filter(|l| l.copy == c).count();
        let _ = writeln!(
            out,
            "{cause:?}: {} methods; copied {}, partly {}, from data {}, missing {}",
            here.len(),
            count(Copy::Copied),
            count(Copy::ForItems),
            count(Copy::FromData),
            count(Copy::Missing)
        );
    }
    let ticks = ticker_lines(data);
    let _ = writeln!(
        out,
        "ticking block entities: {} classes; copied {}, missing {}",
        ticks.len(),
        ticks.iter().filter(|t| t.1).count(),
        ticks.iter().filter(|t| !t.1).count()
    );
    let ents = entity_lines(data);
    let _ = writeln!(
        out,
        "entity types: {}; copied {}, missing {}",
        ents.len(),
        ents.iter().filter(|e| e.1 != Copy::Missing).count(),
        ents.iter().filter(|e| e.1 == Copy::Missing).count()
    );
    for cause in causes {
        let _ = writeln!(out, "\nmissing, {cause:?}:");
        for l in lines.iter().filter(|l| l.cause == cause && l.copy == Copy::Missing) {
            let ids: Vec<&str> = l.blocks.iter().take(4).map(|b| b.trim_start_matches("minecraft:")).collect();
            let more = if l.blocks.len() > 4 { format!(" and {} more", l.blocks.len() - 4) } else { String::new() };
            let _ = writeln!(out, "  {}.{} ({}{more})", l.class, l.method, ids.join(", "));
        }
    }
    let _ = writeln!(out, "\nmissing ticking block entities:");
    for (c, ok, ids) in &ticks {
        if !ok {
            let _ = writeln!(out, "  {c} ({})", ids.iter().take(4).map(|b| b.trim_start_matches("minecraft:")).collect::<Vec<_>>().join(", "));
        }
    }
    let _ = writeln!(out, "\nmissing entity types:");
    let missing: Vec<&str> =
        ents.iter().filter(|e| e.1 == Copy::Missing).map(|e| e.0.trim_start_matches("minecraft:")).collect();
    let _ = writeln!(out, "  {}", missing.join(", "));
    out
}

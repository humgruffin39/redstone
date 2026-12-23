package rdk;

import net.minecraft.world.level.block.entity.BlockEntityType;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.block.EntityBlock;
import net.minecraft.world.item.ItemStack;
import net.minecraft.core.component.DataComponents;
import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.lang.reflect.RecordComponent;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import net.fabricmc.loader.api.FabricLoader;
import net.fabricmc.loader.api.ModContainer;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.world.flag.FeatureFlags;
import net.minecraft.world.item.BlockItem;
import net.minecraft.world.item.Item;
import net.minecraft.world.level.EmptyBlockGetter;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.SupportType;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.properties.Property;
import net.minecraft.world.level.block.WallBlock;
import net.minecraft.world.level.material.FluidState;
import net.minecraft.world.phys.shapes.BooleanOp;
import net.minecraft.world.phys.shapes.Shapes;
import net.minecraft.world.phys.shapes.VoxelShape;

/**
 * Everything the fast simulator needs to know about the game it copies, read from the game itself:
 * every block state's redstone and support facts, each block's class and the behaviour it overrides,
 * the items, and the mods that are loaded.
 */
final class Registry {
    /** The behaviour methods whose overrides tell the simulator what a block reacts to. */
    private static final Set<String> BEHAVIOUR = Set.of(
        "neighborChanged", "updateShape", "tick", "randomTick", "onPlace", "affectNeighborsAfterRemoval",
        "useWithoutItem", "useItemOn", "triggerEvent", "getSignal", "getDirectSignal", "isSignalSource",
        "hasAnalogOutputSignal", "getAnalogOutputSignal", "canSurvive", "entityInside", "onProjectileHit",
        "getStateForPlacement", "setPlacedBy", "playerWillDestroy", "onRemove", "stepOn", "fallOn",
        "shouldRedstoneWireConnectTo", "ownSignal", "mayPlaceOn", "canAttachTo");

    static final int AIR = 1, CONDUCTOR = 2, SIGNAL_SOURCE = 4, ANALOG = 8, BLOCK_ENTITY = 16, REPLACEABLE = 32,
        FLUID = 64, FULL_COLLISION = 128, OCCLUDES = 256, RANDOM_TICKS = 512, SOLID = 1024, EMPTY_COLLISION = 2048, SOLID_RENDER = 4096,
        IGNITED_BY_LAVA = 8192;

    private Registry() {}

    static JsonElement dump() {
        FACES.clear();
        FACE_IDS.clear();
        BOXES.clear();
        BOX_IDS.clear();
        JsonObject o = new JsonObject();
        o.add("mods", mods());
        o.addProperty("redstone_experiments", Rdk.level().enabledFeatures().contains(FeatureFlags.REDSTONE_EXPERIMENTS));
        o.addProperty("minecart_improvements", Rdk.level().enabledFeatures().contains(FeatureFlags.MINECART_IMPROVEMENTS));
        o.add("settings", Settings.dump());
        JsonArray blocks = new JsonArray();
        for (Block b : BuiltInRegistries.BLOCK) {
            blocks.add(block(b));
        }
        o.add("blocks", blocks);
        JsonArray items = new JsonArray();
        for (Item i : BuiltInRegistries.ITEM) {
            JsonArray it = new JsonArray();
            it.add(BuiltInRegistries.ITEM.getKey(i).toString());
            it.add(i.getDefaultMaxStackSize());
            it.add(i instanceof BlockItem bi ? BuiltInRegistries.BLOCK.getKey(bi.getBlock()).toString() : "");
            ItemStack stack = new ItemStack(i);
            it.add(stack.has(DataComponents.COOKING_FUEL));
            it.add(i.canFitInsideContainerItems());
            JsonArray tags = new JsonArray();
            i.builtInRegistryHolder().tags().map(t -> t.location().toString()).sorted().forEach(tags::add);
            it.add(tags);
            it.add(dispense(stack));
            var rem = i.getCraftingRemainder();
            it.add(rem == null ? "" : BuiltInRegistries.ITEM.getKey(rem.item().value()).toString());
            it.add(compost(stack));
            JsonArray resists = new JsonArray();
            var resistant = stack.get(DataComponents.DAMAGE_RESISTANT);
            if (resistant != null) {
                resistant.types().stream().flatMap(h -> h.unwrapKey().stream())
                    .map(k -> k.identifier().toString()).sorted().forEach(resists::add);
            }
            it.add(resists);
            it.add(brewingFuel(stack));
            it.add(stack.getOrDefault(DataComponents.MAX_DAMAGE, 0));
            it.add(cookingFuel(stack));
            var enchantable = stack.get(DataComponents.ENCHANTABLE);
            it.add(enchantable == null ? 0 : enchantable.value());
            it.add(cookingFuelComponent(stack));
            it.add(defaultComponents(stack));
            it.add(stack.getHoverName().getString());
            it.add(ownComponents(stack));
            items.add(it);
        }
        o.add("items", items);
        o.add("recipes", recipes());
        o.add("entities", entities());
        o.add("jukebox_songs", jukeboxSongs());
        o.add("tree_growers", treeGrowers());
        o.add("features", features());
        o.add("block_state_providers", blockStateProviders());
        o.add("loot_tables", lootTables());
        o.add("predicates", predicates());
        o.add("trial_spawners", trialSpawners());
        o.add("enchantments", registryList(net.minecraft.core.registries.Registries.ENCHANTMENT, net.minecraft.world.item.enchantment.Enchantment.DIRECT_CODEC));
        o.add("enchantment_providers", enchantmentProviders());
        o.add("villager_trades", registryJson(net.minecraft.core.registries.Registries.VILLAGER_TRADE, net.minecraft.world.item.trading.VillagerTrade.CODEC));
        o.add("trade_sets", registryJson(net.minecraft.core.registries.Registries.TRADE_SET, net.minecraft.world.item.trading.TradeSet.CODEC));
        o.add("dispense_behaviors", registryJson(net.minecraft.core.registries.Registries.DISPENSE_BEHAVIOR, net.minecraft.core.dispenser.DispenseBehavior.LIST_CODEC));
        o.add("block_transformers", registryJson(net.minecraft.core.registries.Registries.BLOCK_TRANSFORMER, net.minecraft.core.component.BlockTransformer.DIRECT_CODEC));
        o.add("damage_types", registryJson(net.minecraft.core.registries.Registries.DAMAGE_TYPE, net.minecraft.world.damagesource.DamageType.DIRECT_CODEC));
        o.add("sulfur_cube_archetypes", registryList(net.minecraft.core.registries.Registries.SULFUR_CUBE_ARCHETYPE, net.minecraft.world.entity.SulfurCubeArchetype.DIRECT_CODEC));
        o.add("biomes", biomes());
        o.add("structures", registryList(net.minecraft.core.registries.Registries.STRUCTURE, net.minecraft.world.level.levelgen.structure.Structure.DIRECT_CODEC));
        JsonObject spawnVariants = new JsonObject();
        spawnVariants.add("minecraft:wolf_variant", registryList(net.minecraft.core.registries.Registries.WOLF_VARIANT, net.minecraft.world.entity.animal.wolf.WolfVariant.DIRECT_CODEC));
        spawnVariants.add("minecraft:cat_variant", registryList(net.minecraft.core.registries.Registries.CAT_VARIANT, net.minecraft.world.entity.animal.feline.CatVariant.DIRECT_CODEC));
        spawnVariants.add("minecraft:pig_variant", registryList(net.minecraft.core.registries.Registries.PIG_VARIANT, net.minecraft.world.entity.animal.pig.PigVariant.DIRECT_CODEC));
        spawnVariants.add("minecraft:cow_variant", registryList(net.minecraft.core.registries.Registries.COW_VARIANT, net.minecraft.world.entity.animal.cow.CowVariant.DIRECT_CODEC));
        spawnVariants.add("minecraft:chicken_variant", registryList(net.minecraft.core.registries.Registries.CHICKEN_VARIANT, net.minecraft.world.entity.animal.chicken.ChickenVariant.DIRECT_CODEC));
        spawnVariants.add("minecraft:frog_variant", registryList(net.minecraft.core.registries.Registries.FROG_VARIANT, net.minecraft.world.entity.animal.frog.FrogVariant.DIRECT_CODEC));
        spawnVariants.add("minecraft:zombie_nautilus_variant", registryList(net.minecraft.core.registries.Registries.ZOMBIE_NAUTILUS_VARIANT, net.minecraft.world.entity.animal.nautilus.ZombieNautilusVariant.DIRECT_CODEC));
        o.add("spawn_variants", spawnVariants);
        o.add("painting_variants", registryList(net.minecraft.core.registries.Registries.PAINTING_VARIANT, net.minecraft.world.entity.decoration.painting.PaintingVariant.DIRECT_CODEC));
        o.add("potions", registryIds(net.minecraft.core.registries.BuiltInRegistries.POTION));
        o.add("potion_names", potionNames());
        o.add("component_names", componentNames());
        o.add("item_modifiers", registryJson(net.minecraft.core.registries.Registries.ITEM_MODIFIER, net.minecraft.world.level.storage.loot.functions.LootItemFunctions.TYPED_CODEC));
        o.add("context_int_providers", registryJson(net.minecraft.core.registries.Registries.CONTEXT_INT_PROVIDER, net.minecraft.world.level.storage.loot.providers.number.ints.ContextIntProviders.DIRECT_CODEC));
        o.add("context_float_providers", registryJson(net.minecraft.core.registries.Registries.CONTEXT_FLOAT_PROVIDER, net.minecraft.world.level.storage.loot.providers.number.floats.ContextFloatProviders.DIRECT_CODEC));
        JsonObject registryTags = new JsonObject();
        registryTags.add("minecraft:enchantment", tagsOf(net.minecraft.core.registries.Registries.ENCHANTMENT));
        registryTags.add("minecraft:instrument", tagsOf(net.minecraft.core.registries.Registries.INSTRUMENT));
        registryTags.add("minecraft:painting_variant", tagsOf(net.minecraft.core.registries.Registries.PAINTING_VARIANT));
        registryTags.add("minecraft:potion", tagsOf(net.minecraft.core.registries.Registries.POTION));
        registryTags.add("minecraft:entity_type", tagsOf(net.minecraft.core.registries.Registries.ENTITY_TYPE));
        registryTags.add("minecraft:damage_type", tagsOf(net.minecraft.core.registries.Registries.DAMAGE_TYPE));
        registryTags.add("minecraft:mob_effect", tagsOf(net.minecraft.core.registries.Registries.MOB_EFFECT));
        registryTags.add("minecraft:villager_trade", tagsOf(net.minecraft.core.registries.Registries.VILLAGER_TRADE));
        registryTags.add("minecraft:loot_table", tagsOf(net.minecraft.core.registries.Registries.LOOT_TABLE));
        registryTags.add("minecraft:worldgen/biome", tagsOf(net.minecraft.core.registries.Registries.BIOME));
        registryTags.add("minecraft:worldgen/structure", tagsOf(net.minecraft.core.registries.Registries.STRUCTURE));
        // Items and blocks carry their tags already; these keep the order a tag is drawn from in.
        registryTags.add("minecraft:item", tagsOf(net.minecraft.core.registries.Registries.ITEM));
        // Blocks carry their tags already; this keeps the order a tag is drawn from in.
        registryTags.add("minecraft:banner_pattern", tagsOf(net.minecraft.core.registries.Registries.BANNER_PATTERN));
        registryTags.add("minecraft:block", tagsOf(net.minecraft.core.registries.Registries.BLOCK));
        o.add("registry_tags", registryTags);
        JsonArray faces = new JsonArray();
        for (List<Integer> f : FACES) {
            JsonArray rows = new JsonArray();
            f.forEach(rows::add);
            faces.add(rows);
        }
        o.add("faces", faces);
        JsonArray shapes = new JsonArray();
        for (List<Double> b : BOXES) {
            JsonArray nums = new JsonArray();
            b.forEach(nums::add);
            shapes.add(nums);
        }
        o.add("shapes", shapes);
        return o;
    }

    static JsonArray mods() {
        JsonArray out = new JsonArray();
        for (ModContainer m : FabricLoader.getInstance().getAllMods()) {
            JsonArray e = new JsonArray();
            e.add(m.getMetadata().getId());
            e.add(m.getMetadata().getVersion().getFriendlyString());
            out.add(e);
        }
        return out;
    }

    /** Whether Carpet or an addition to it put the method there, for a rule that {@link Settings} tells. */
    private static boolean ofCarpet(Method m) {
        var merged = m.getAnnotation(org.spongepowered.asm.mixin.transformer.meta.MixinMerged.class);
        return merged != null && merged.mixin().startsWith("carpet");
    }

    private static JsonObject block(Block b) {
        JsonObject o = new JsonObject();
        o.addProperty("id", BuiltInRegistries.BLOCK.getKey(b).toString());
        JsonArray classes = new JsonArray();
        // `getDeclaredMethods` has no order of its own.
        Set<String> overrides = new java.util.TreeSet<>();
        JsonObject declared = new JsonObject();
        Set<String> seen = new HashSet<>();
        Set<String> interfaces = new java.util.TreeSet<>();
        for (Class<?> c = b.getClass(); c != null && c != BlockBehaviour.class; c = c.getSuperclass()) {
            classes.add(c.getSimpleName());
            addInterfaces(c, interfaces);
            if (c == Block.class) {
                continue;
            }
            for (Method m : c.getDeclaredMethods()) {
                if (ofCarpet(m)) {
                    continue;
                }
                if (BEHAVIOUR.contains(m.getName()) && seen.add(m.getName())) {
                    overrides.add(m.getName());
                }
                boolean behaviour = BEHAVIOUR.contains(m.getName()) || BASE.contains(signature(m));
                if (!m.isSynthetic() && behaviour && !declared.has(m.getName())) {
                    declared.addProperty(m.getName(), c.getSimpleName());
                }
            }
        }
        interfaces.forEach(classes::add);
        o.add("classes", classes);
        JsonArray sorted = new JsonArray();
        overrides.forEach(sorted::add);
        o.add("overrides", sorted);
        o.add("declared", declared);
        o.add("fields", fields(b));
        o.addProperty("hardness", b.defaultDestroyTime());
        o.addProperty("resistance", b.getExplosionResistance());
        o.addProperty("ignite", fireOdds(b, "igniteOdds"));
        o.addProperty("burn", fireOdds(b, "burnOdds"));
        o.addProperty("item", BuiltInRegistries.ITEM.getKey(b.asItem()).toString());
        JsonArray tags = new JsonArray();
        b.builtInRegistryHolder().tags().map(t -> t.location().toString()).sorted().forEach(tags::add);
        o.add("tags", tags);
        o.addProperty("instrument", b.defaultBlockState().instrument().getSerializedName());
        o.addProperty("ticker", ticker(b));
        o.addProperty("requires_tool", b.defaultBlockState().requiresCorrectToolForDrops());
        o.addProperty("loot", b.getLootTable().map(k -> k.identifier().toString()).orElse(""));
        JsonArray motion = new JsonArray();
        motion.add(b.getFriction());
        motion.add(b.getSpeedFactor());
        motion.add(b.getJumpFactor());
        motion.add(b.getBounceRestitution());
        o.add("motion", motion);
        o.addProperty("offset", offsetType(b));

        List<Property<?>> props = new ArrayList<>(b.getStateDefinition().getProperties());
        JsonArray ps = new JsonArray();
        for (Property<?> p : props) {
            JsonArray pv = new JsonArray();
            pv.add(p.getName());
            JsonArray values = new JsonArray();
            for (Object v : p.getPossibleValues()) {
                values.add(name(p, v));
            }
            pv.add(values);
            ps.add(pv);
        }
        o.add("props", ps);
        JsonArray states = new JsonArray();
        List<BlockState> all = b.getStateDefinition().getPossibleStates();
        for (BlockState s : all) {
            states.add(state(s, props));
        }
        o.add("states", states);
        o.addProperty("default", all.indexOf(b.defaultBlockState()));
        return o;
    }

    /** Every method a block may override: those of {@code BlockBehaviour} and {@code Block}. */
    private static final Set<String> BASE = baseMethods();

    private static Set<String> baseMethods() {
        Set<String> out = new HashSet<>();
        for (Class<?> c : List.of(BlockBehaviour.class, Block.class)) {
            for (Method m : c.getDeclaredMethods()) {
                int mod = m.getModifiers();
                if (!Modifier.isStatic(mod) && !Modifier.isPrivate(mod) && !Modifier.isFinal(mod) && !m.isSynthetic()) {
                    out.add(signature(m));
                }
            }
        }
        return out;
    }

    private static String signature(Method m) {
        return m.getName() + java.util.Arrays.toString(m.getParameterTypes());
    }

    /** Each entity type: its id and its classes up to {@code Entity}. */
    static JsonArray entities() {
        JsonArray out = new JsonArray();
        for (var t : BuiltInRegistries.ENTITY_TYPE) {
            JsonArray e = new JsonArray();
            e.add(BuiltInRegistries.ENTITY_TYPE.getKey(t).toString());
            JsonArray classes = new JsonArray();
            try {
                var made = t.create(Rdk.level(), net.minecraft.world.entity.EntitySpawnReason.COMMAND);
                for (Class<?> c = made == null ? null : made.getClass(); c != null && c != Object.class; c = c.getSuperclass()) {
                    classes.add(c.getSimpleName());
                }
            } catch (RuntimeException ex) {
                // Some types cannot be made outside their own setting; their id is enough.
            }
            e.add(classes);
            out.add(e);
        }
        return out;
    }

    private static void addInterfaces(Class<?> c, Set<String> out) {
        for (Class<?> i : c.getInterfaces()) {
            if (out.add(i.getSimpleName())) {
                addInterfaces(i, out);
            }
        }
    }

    /** Whether the block's block entity ticks on the server, in any of its states. */
    @SuppressWarnings({"unchecked", "rawtypes"})
    private static boolean ticker(Block b) {
        if (!(b instanceof EntityBlock eb)) {
            return false;
        }
        for (BlockState s : b.getStateDefinition().getPossibleStates()) {
            try {
                BlockEntity be = eb.newBlockEntity(BlockPos.ZERO, s);
                if (be != null && eb.getTicker(Rdk.level(), s, (BlockEntityType) be.getType()) != null) {
                    return true;
                }
            } catch (RuntimeException e) {
                // A state the block entity cannot be made for.
            }
        }
        return false;
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    private static String name(Property p, Object v) {
        return p.getName((Comparable) v);
    }

    /**
     * One state: `[values, flags, push, support, colour, light, weak, strong, analog, fluid, cover,
     * collision, lighting]`.
     *
     * `values` are indices into the block's property values. `support` packs the faces that are
     * sturdy for full, centre and rigid support in bits 0-5, 6-11 and 12-17, by direction ordinal.
     * `weak` and `strong` are the signal out of each face when the state alone decides it, or null.
     */
    private static JsonArray state(BlockState s, List<Property<?>> props) {
        EmptyBlockGetter g = EmptyBlockGetter.INSTANCE;
        BlockPos o = BlockPos.ZERO;
        JsonArray a = new JsonArray();
        JsonArray values = new JsonArray();
        for (Property<?> p : props) {
            values.add(new ArrayList<>(p.getPossibleValues()).indexOf(s.getValue(p)));
        }
        a.add(values);
        int flags = 0;
        flags |= s.isAir() ? AIR : 0;
        flags |= safe(() -> s.isRedstoneConductor(g, o)) ? CONDUCTOR : 0;
        flags |= s.isSignalSource() ? SIGNAL_SOURCE : 0;
        flags |= s.hasAnalogOutputSignal() ? ANALOG : 0;
        flags |= s.hasBlockEntity() ? BLOCK_ENTITY : 0;
        flags |= s.canBeReplaced() ? REPLACEABLE : 0;
        flags |= !s.getFluidState().isEmpty() ? FLUID : 0;
        flags |= safe(() -> s.isCollisionShapeFullBlock(g, o)) ? FULL_COLLISION : 0;
        flags |= s.canOcclude() ? OCCLUDES : 0;
        flags |= s.isRandomlyTicking() ? RANDOM_TICKS : 0;
        flags |= s.isSolid() ? SOLID : 0;
        flags |= safe(() -> s.getCollisionShape(g, o).isEmpty()) ? EMPTY_COLLISION : 0;
        flags |= s.isSolidRender() ? SOLID_RENDER : 0;
        flags |= s.ignitedByLava() ? IGNITED_BY_LAVA : 0;
        a.add(flags);
        a.add(s.getPistonPushReaction().ordinal());
        int support = 0;
        SupportType[] types = {SupportType.FULL, SupportType.CENTER, SupportType.RIGID};
        for (int t = 0; t < 3; t++) {
            for (Direction d : Direction.values()) {
                SupportType type = types[t];
                if (safe(() -> s.isFaceSturdy(g, o, d, type))) {
                    support |= 1 << (t * 6 + d.ordinal());
                }
            }
        }
        a.add(support);
        a.add(safeInt(() -> s.getMapColor(g, o).col, 0));
        a.add(s.getLightEmission());
        if (s.isSignalSource()) {
            JsonArray weak = new JsonArray();
            JsonArray strong = new JsonArray();
            for (Direction d : Direction.values()) {
                weak.add(safeInt(() -> s.getSignal(g, o, d), -1));
                strong.add(safeInt(() -> s.getDirectSignal(g, o, d), -1));
            }
            a.add(weak);
            a.add(strong);
        } else {
            a.add((JsonElement) null);
            a.add((JsonElement) null);
        }
        a.add(s.hasAnalogOutputSignal() ? safeInt(() -> s.getAnalogOutputSignal(null, o, Direction.NORTH), -1) : -1);
        FluidState f = s.getFluidState();
        a.add(f.isEmpty() ? "" : BuiltInRegistries.FLUID.getKey(f.getType()) + ":" + f.getAmount() + (f.isSource() ? ":source" : ""));
        a.add(cover(s));
        a.add(collision(s));
        a.add(lighting(s));
        return a;
    }

    /**
     * How light passes the state: `[dampening, skylight]`, then six face masks of its occlusion
     * shape by direction, as indices into `FACES`, when the light engine looks at its shape
     * (`LightEngine.isEmptyShape` false). `skylight` is 1 when skylight goes down through it.
     */
    private static JsonArray lighting(BlockState s) {
        JsonArray a = new JsonArray();
        a.add(s.getLightDampening());
        a.add(s.propagatesSkylightDown() ? 1 : 0);
        if (s.canOcclude() && s.useShapeForLightOcclusion()) {
            List<net.minecraft.world.phys.AABB> boxes = s.getOcclusionShape().toAabbs();
            for (Direction d : Direction.values()) {
                a.add(faceId(boxes, d));
            }
        }
        return a;
    }

    /** The layer of `boxes` touching side `d`, as an index into `FACES`. */
    private static int faceId(List<net.minecraft.world.phys.AABB> boxes, Direction d) {
        List<Integer> rows = new ArrayList<>();
        for (int v = 0; v < 16; v++) {
            int row = 0;
            for (int u = 0; u < 16; u++) {
                if (covers(boxes, d, (u + 0.5) / 16, (v + 0.5) / 16)) {
                    row |= 1 << u;
                }
            }
            rows.add(row);
        }
        return FACE_IDS.computeIfAbsent(rows, r -> {
            FACES.add(r);
            return FACES.size() - 1;
        });
    }

    /**
     * How many layers the item adds to a composter, as its `layers` provider is written: a number,
     * or the provider the reference names resolved and written out. Null when it does not compost.
     */
    private static JsonElement compost(ItemStack stack) {
        var comp = stack.get(DataComponents.COMPOSTABLE);
        if (comp == null) {
            return com.google.gson.JsonNull.INSTANCE;
        }
        var layers = comp.layers();
        if (layers instanceof net.minecraft.world.level.storage.loot.providers.number.ints.ResolvableInt.Constant k) {
            return new com.google.gson.JsonPrimitive(k.value());
        }
        var ref = (net.minecraft.world.level.storage.loot.providers.number.ints.ResolvableInt.Reference) layers;
        var lookup = Rdk.server.reloadableRegistries().lookup();
        var ops = lookup.createSerializationContext(com.mojang.serialization.JsonOps.INSTANCE);
        return lookup
            .lookupOrThrow(net.minecraft.core.registries.Registries.CONTEXT_INT_PROVIDER)
            .get(ref.key())
            .flatMap(h -> net.minecraft.world.level.storage.loot.providers.number.ints.ContextIntProviders.DIRECT_CODEC
                .encodeStart(ops, h.value()).result())
            .orElse(com.google.gson.JsonNull.INSTANCE);
    }

    /**
     * The crafting recipes in the order `RecipeMap.getRecipesFor` tries them, each as its data file
     * writes it plus its `id`.
     */
    /**
     * The block's {@code OffsetType} as its offset function shows it: empty for none, {@code xyz}
     * when it moves some column up or down, else {@code xz}.
     */
    private static String offsetType(Block b) {
        BlockState s = b.defaultBlockState();
        if (!s.hasOffsetFunction()) {
            return "";
        }
        for (int x = 0; x < 16; x++) {
            if (s.getOffset(new BlockPos(x, 0, 0)).y != 0.0) {
                return "xyz";
            }
        }
        return "xz";
    }

    /**
     * {@code FireBlock.igniteOdds} (how readily fire takes to the block) or {@code burnOdds} (how
     * readily fire burns it away), 0 for never.
     */
    @SuppressWarnings("unchecked")
    private static int fireOdds(Block b, String field) {
        try {
            Field f = net.minecraft.world.level.block.FireBlock.class.getDeclaredField(field);
            f.setAccessible(true);
            var odds = (it.unimi.dsi.fastutil.objects.Object2IntMap<Block>) f.get(net.minecraft.world.level.block.Blocks.FIRE);
            return odds.getInt(b);
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
    }

    /** Reads brewing fuel as a brewing stand does, through its own loot context. */
    private static final class FuelProbe extends net.minecraft.world.level.block.entity.BrewingStandBlockEntity {
        FuelProbe() {
            super(net.minecraft.core.BlockPos.ZERO, net.minecraft.world.level.block.Blocks.BREWING_STAND.defaultBlockState());
        }

        JsonElement read(net.minecraft.world.item.component.BrewingFuel fuel) {
            JsonArray a = new JsonArray();
            a.add(getUses(Rdk.level(), fuel));
            a.add(getSpeedMultiplier(Rdk.level(), fuel));
            return a;
        }
    }

    /** Reads cooking fuel as a furnace does, through its own loot context. */
    private static final class CookProbe extends net.minecraft.world.level.block.entity.FurnaceBlockEntity {
        CookProbe() {
            super(net.minecraft.core.BlockPos.ZERO, net.minecraft.world.level.block.Blocks.FURNACE.defaultBlockState());
        }

        JsonElement read(ItemStack stack) {
            JsonArray a = new JsonArray();
            a.add(getBurnDuration(Rdk.level(), stack));
            a.add(getSpeedMultiplier(Rdk.level(), stack));
            return a;
        }
    }

    /** The burn time and speed multiplier its {@code COOKING_FUEL} gives a furnace, or null. */
    /**
     * The songs records play in a jukebox, by item: `[item, length in ticks, comparator output]`,
     * from `JukeboxSong.fromStack`.
     */
    private static JsonArray jukeboxSongs() {
        JsonArray out = new JsonArray();
        for (Item i : BuiltInRegistries.ITEM) {
            net.minecraft.world.item.JukeboxSong.fromStack(new ItemStack(i)).ifPresent(h -> {
                JsonArray row = new JsonArray();
                row.add(BuiltInRegistries.ITEM.getKey(i).toString());
                row.add(h.value().lengthInTicks());
                row.add(h.value().comparatorOutput());
                out.add(row);
            });
        }
        return out;
    }

    /** Every {@code TreeGrower} by the name of the constant that holds it: a grower has none itself. */
    private static Map<String, net.minecraft.world.level.block.grower.TreeGrower> growers() {
        Map<String, net.minecraft.world.level.block.grower.TreeGrower> out = new java.util.LinkedHashMap<>();
        try {
            for (Field f : net.minecraft.world.level.block.grower.TreeGrower.class.getFields()) {
                if (Modifier.isStatic(f.getModifiers()) && f.get(null) instanceof net.minecraft.world.level.block.grower.TreeGrower g) {
                    out.put(f.getName().toLowerCase(java.util.Locale.ROOT), g);
                }
            }
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
        return out;
    }

    private static String treeGrowerName(net.minecraft.world.level.block.grower.TreeGrower g) {
        return growers().entrySet().stream().filter(e -> e.getValue() == g).map(Map.Entry::getKey).findFirst().orElse("");
    }

    /**
     * Every {@code TreeGrower} by name: its {@code trees}, {@code megaTrees} and {@code flowerTrees}
     * as {@code [feature, weight]} rows in their order, and {@code shortestTreeType}.
     */
    private static JsonObject treeGrowers() {
        JsonObject out = new JsonObject();
        try {
            Class<?> c = net.minecraft.world.level.block.grower.TreeGrower.class;
            for (var e : growers().entrySet()) {
                JsonObject g = new JsonObject();
                for (String list : List.of("trees", "megaTrees", "flowerTrees")) {
                    Field f = c.getDeclaredField(list);
                    f.setAccessible(true);
                    JsonArray rows = new JsonArray();
                    for (var w : ((net.minecraft.util.random.WeightedList<?>) f.get(e.getValue())).unwrap()) {
                        JsonArray row = new JsonArray();
                        row.add(((net.minecraft.resources.ResourceKey<?>) w.value()).identifier().toString());
                        row.add(w.weight());
                        rows.add(row);
                    }
                    g.add(list, rows);
                }
                Field shortest = c.getDeclaredField("shortestTreeType");
                shortest.setAccessible(true);
                Object k = shortest.get(e.getValue());
                g.addProperty("shortestTreeType", k == null ? "" : ((net.minecraft.resources.ResourceKey<?>) k).identifier().toString());
                out.add(e.getKey(), g);
            }
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
        return out;
    }

    /**
     * `value` as `codec` writes it. One it cannot write is left out of the dump, so the server's
     * log says which.
     */
    private static <T> java.util.Optional<JsonElement> written(com.mojang.serialization.Codec<T> codec, com.mojang.serialization.DynamicOps<JsonElement> ops, T value, Object of) {
        var json = codec.encodeStart(ops, value);
        json.ifError(e -> Rdk.LOG.warn("rdk cannot dump {}: {}", of, e.message()));
        return json.result();
    }

    /** Every feature of the {@code worldgen/feature} registry, as its codec writes it. */
    private static JsonObject features() {
        var access = Rdk.server.registryAccess();
        var ops = access.createSerializationContext(com.mojang.serialization.JsonOps.INSTANCE);
        JsonObject out = new JsonObject();
        var registry = access.lookupOrThrow(net.minecraft.core.registries.Registries.FEATURE);
        registry.listElements().sorted(java.util.Comparator.comparing(h -> h.key().identifier().toString())).forEach(h -> {
            var json = written(net.minecraft.world.level.levelgen.feature.Feature.DIRECT_CODEC, ops, h.value(), h.key().identifier());
            json.ifPresent(j -> out.add(h.key().identifier().toString(), j));
        });
        return out;
    }

    /**
     * Every biome of the {@code worldgen/biome} registry, by id: what its codec writes without its
     * carvers and features, and {@code bone_meal_features}, what {@code getBoneMealFeatures} gives
     * in its order: each feature's id, or the feature written out when it has none.
     */
    private static JsonObject biomes() {
        var access = Rdk.server.registryAccess();
        var ops = access.createSerializationContext(com.mojang.serialization.JsonOps.INSTANCE);
        JsonObject out = new JsonObject();
        var features = access.lookupOrThrow(net.minecraft.core.registries.Registries.FEATURE);
        var registry = access.lookupOrThrow(net.minecraft.core.registries.Registries.BIOME);
        registry.listElements().sorted(java.util.Comparator.comparing(h -> h.key().identifier().toString())).forEach(h -> {
            var json = written(net.minecraft.world.level.biome.Biome.DIRECT_CODEC, ops, h.value(), h.key().identifier());
            if (json.isEmpty()) {
                return;
            }
            JsonObject biome = json.get().getAsJsonObject().deepCopy();
            biome.remove("carvers");
            biome.remove("features");
            JsonArray grown = new JsonArray();
            for (var feature : h.value().getGenerationSettings().getBoneMealFeatures()) {
                var key = features.getKey(feature);
                if (key != null) {
                    grown.add(key.toString());
                } else {
                    written(net.minecraft.world.level.levelgen.feature.Feature.DIRECT_CODEC, ops, feature, h.key().identifier()).ifPresent(grown::add);
                }
            }
            biome.add("bone_meal_features", grown);
            out.add(h.key().identifier().toString(), biome);
        });
        return out;
    }

    /** Every trial spawner configuration of the {@code trial_spawner} registry, as its codec writes it. */
    private static JsonObject trialSpawners() {
        var access = Rdk.server.registryAccess();
        var ops = access.createSerializationContext(com.mojang.serialization.JsonOps.INSTANCE);
        JsonObject out = new JsonObject();
        var registry = access.lookupOrThrow(net.minecraft.core.registries.Registries.TRIAL_SPAWNER_CONFIG);
        registry.listElements().sorted(java.util.Comparator.comparing(h -> h.key().identifier().toString())).forEach(h -> {
            var json = written(net.minecraft.world.level.block.entity.trialspawner.TrialSpawnerConfig.DIRECT_CODEC, ops, h.value(), h.key().identifier());
            json.ifPresent(j -> out.add(h.key().identifier().toString(), j));
        });
        return out;
    }

    /** Every provider of the {@code enchantment_provider} registry, as its codec writes it, by id. */
    private static JsonObject enchantmentProviders() {
        var access = Rdk.server.registryAccess();
        var ops = access.createSerializationContext(com.mojang.serialization.JsonOps.INSTANCE);
        JsonObject out = new JsonObject();
        var registry = access.lookupOrThrow(net.minecraft.core.registries.Registries.ENCHANTMENT_PROVIDER);
        registry.listElements().sorted(java.util.Comparator.comparing(h -> h.key().identifier().toString())).forEach(h -> {
            var json = written(net.minecraft.world.item.enchantment.providers.EnchantmentProvider.DIRECT_CODEC, ops, h.value(), h.key().identifier());
            json.ifPresent(j -> out.add(h.key().identifier().toString(), j));
        });
        return out;
    }

    /**
     * Every element of a registry the server loaded with its data, as {@code codec} writes it,
     * by id; references to other registries' elements stay ids. The reloadable registries (item
     * modifiers, the number providers loot data loads) are read too.
     */
    private static <T> JsonObject registryJson(net.minecraft.resources.ResourceKey<? extends net.minecraft.core.Registry<T>> key, com.mojang.serialization.Codec<T> codec) {
        JsonObject out = new JsonObject();
        net.minecraft.core.HolderLookup.Provider[] sources = {Rdk.server.registryAccess(), Rdk.server.reloadableRegistries().lookup()};
        for (var source : sources) {
            var ops = source.createSerializationContext(com.mojang.serialization.JsonOps.INSTANCE);
            var registry = source.lookup(key);
            if (registry.isEmpty()) {
                continue;
            }
            registry.get().listElements().sorted(java.util.Comparator.comparing(h -> h.key().identifier().toString())).forEach(h -> {
                var json = written(codec, ops, h.value(), h.key().identifier());
                json.ifPresent(j -> out.add(h.key().identifier().toString(), j));
            });
        }
        return out;
    }

    /**
     * Every element of a synchronized registry as {@code [id, definition]}, in the registry's own
     * order, which a search for the first match goes by.
     */
    private static <T> JsonArray registryList(net.minecraft.resources.ResourceKey<? extends net.minecraft.core.Registry<T>> key, com.mojang.serialization.Codec<T> codec) {
        JsonArray out = new JsonArray();
        var ops = Rdk.server.registryAccess().createSerializationContext(com.mojang.serialization.JsonOps.INSTANCE);
        Rdk.server.registryAccess().lookupOrThrow(key).listElements().forEach(h -> {
            written(codec, ops, h.value(), h.key().identifier()).ifPresent(j -> {
                JsonArray pair = new JsonArray();
                pair.add(h.key().identifier().toString());
                pair.add(j);
                out.add(pair);
            });
        });
        return out;
    }

    /** {@code Potion.name} of each potion, which ends the translation key of the items that hold it. */
    private static JsonObject potionNames() {
        JsonObject out = new JsonObject();
        for (var potion : BuiltInRegistries.POTION) {
            out.addProperty(BuiltInRegistries.POTION.getKey(potion).toString(), potion.name());
        }
        return out;
    }

    /**
     * The text of each translation key {@code Item.getName} may take from a component: potions and
     * tipped arrows, shields with a base colour, a player's head and a compass with a lodestone.
     */
    private static JsonObject componentNames() {
        var language = net.minecraft.locale.Language.getInstance();
        Set<String> keys = new java.util.TreeSet<>();
        for (Item i : BuiltInRegistries.ITEM) {
            String id = i.getDescriptionId();
            if (i instanceof net.minecraft.world.item.PotionItem || i instanceof net.minecraft.world.item.TippedArrowItem) {
                keys.add(id);
                keys.add(id + ".effect.empty");
                for (var potion : BuiltInRegistries.POTION) {
                    keys.add(id + ".effect." + potion.name());
                }
            } else if (i instanceof net.minecraft.world.item.ShieldItem) {
                for (var colour : net.minecraft.world.item.DyeColor.values()) {
                    keys.add(id + "." + colour.getName());
                }
            } else if (i instanceof net.minecraft.world.item.PlayerHeadItem) {
                keys.add(id + ".named");
            }
        }
        keys.add("item.minecraft.lodestone_compass");
        JsonObject out = new JsonObject();
        for (String key : keys) {
            out.addProperty(key, language.getOrDefault(key));
        }
        return out;
    }

    /** The ids of a built-in registry, in its order. */
    private static <T> JsonArray registryIds(net.minecraft.core.Registry<T> registry) {
        JsonArray out = new JsonArray();
        for (T value : registry) {
            out.add(registry.getKey(value).toString());
        }
        return out;
    }

    /**
     * Every tag of a registry by id, each with its elements' ids in the tag's own order (the order
     * {@code HolderSet.getRandomElement} and the like draw from).
     */
    private static <T> JsonObject tagsOf(net.minecraft.resources.ResourceKey<? extends net.minecraft.core.Registry<T>> key) {
        JsonObject out = new JsonObject();
        // Loot tables and the like live in the reloadable registries.
        java.util.Optional<? extends net.minecraft.core.HolderLookup.RegistryLookup<T>> found = Rdk.server.registryAccess().lookup(key);
        if (found.isEmpty()) {
            found = Rdk.server.reloadableRegistries().lookup().lookup(key);
        }
        if (found.isEmpty()) {
            return out;
        }
        net.minecraft.core.HolderLookup.RegistryLookup<T> registry = found.get();
        registry.listTags().sorted(java.util.Comparator.comparing(t -> t.key().location().toString())).forEach(t -> {
            JsonArray ids = new JsonArray();
            t.stream().forEach(h -> h.unwrapKey().ifPresent(k -> ids.add(k.identifier().toString())));
            out.add(t.key().location().toString(), ids);
        });
        return out;
    }

    /** Every loot predicate of the {@code predicate} registry, as its codec writes it, by id. */
    private static JsonObject predicates() {
        var lookup = Rdk.server.reloadableRegistries().lookup();
        var ops = lookup.createSerializationContext(com.mojang.serialization.JsonOps.INSTANCE);
        JsonObject out = new JsonObject();
        var registry = lookup.lookupOrThrow(net.minecraft.core.registries.Registries.PREDICATE);
        registry.listElements().sorted(java.util.Comparator.comparing(h -> h.key().identifier().toString())).forEach(h -> {
            var json = written(net.minecraft.world.level.storage.loot.predicates.LootItemCondition.DIRECT_CODEC, ops, h.value(), h.key().identifier());
            json.ifPresent(j -> out.add(h.key().identifier().toString(), j));
        });
        return out;
    }

    /** Every loot table, as its codec writes it, by id. */
    private static JsonObject lootTables() {
        var lookup = Rdk.server.reloadableRegistries().lookup();
        var ops = lookup.createSerializationContext(com.mojang.serialization.JsonOps.INSTANCE);
        JsonObject out = new JsonObject();
        var registry = lookup.lookupOrThrow(net.minecraft.core.registries.Registries.LOOT_TABLE);
        registry.listElements().sorted(java.util.Comparator.comparing(h -> h.key().identifier().toString())).forEach(h -> {
            var json = written(net.minecraft.world.level.storage.loot.LootTable.DIRECT_CODEC, ops, h.value(), h.key().identifier());
            json.ifPresent(j -> out.add(h.key().identifier().toString(), j));
        });
        return out;
    }

    /** Every provider of the {@code worldgen/block_state_provider} registry, as its codec writes it. */
    private static JsonObject blockStateProviders() {
        var access = Rdk.server.registryAccess();
        var ops = access.createSerializationContext(com.mojang.serialization.JsonOps.INSTANCE);
        JsonObject out = new JsonObject();
        var registry = access.lookupOrThrow(net.minecraft.core.registries.Registries.BLOCK_STATE_PROVIDER);
        registry.listElements().sorted(java.util.Comparator.comparing(h -> h.key().identifier().toString())).forEach(h -> {
            var json = written(net.minecraft.world.level.levelgen.feature.stateproviders.BlockStateProvider.DIRECT_CODEC, ops, h.value(), h.key().identifier());
            json.ifPresent(j -> out.add(h.key().identifier().toString(), j));
        });
        return out;
    }

    /**
     * Its {@code COOKING_FUEL} component as the codec writes it, or null: the burn time and speed
     * multiplier as numbers or the providers they name, which the furnace kind decides.
     */
    private static JsonElement cookingFuelComponent(ItemStack stack) {
        var fuel = stack.get(DataComponents.COOKING_FUEL);
        if (fuel == null) {
            return com.google.gson.JsonNull.INSTANCE;
        }
        var ops = Rdk.server.registryAccess().createSerializationContext(com.mojang.serialization.JsonOps.INSTANCE);
        return written(DataComponents.COOKING_FUEL.codecOrThrow(), ops, fuel, BuiltInRegistries.ITEM.getKey(stack.getItem())).orElse(com.google.gson.JsonNull.INSTANCE);
    }

    /**
     * The item's own components the simulator reads as the codec writes them, by id: its
     * {@code BLOCKS_ATTACKS} (how it blocks), {@code WEAPON} (what a hit with it wears and how
     * long it keeps a shield down), {@code ATTRIBUTE_MODIFIERS} when it has any, and what
     * anvils, looms, smithing tables and books ask for.
     */
    private static JsonObject defaultComponents(ItemStack stack) {
        JsonObject out = new JsonObject();
        var ops = Rdk.server.registryAccess().createSerializationContext(com.mojang.serialization.JsonOps.INSTANCE);
        var blocks = stack.get(DataComponents.BLOCKS_ATTACKS);
        if (blocks != null) {
            written(DataComponents.BLOCKS_ATTACKS.codecOrThrow(), ops, blocks, BuiltInRegistries.ITEM.getKey(stack.getItem())).ifPresent(j -> out.add("minecraft:blocks_attacks", j));
        }
        var weapon = stack.get(DataComponents.WEAPON);
        if (weapon != null) {
            written(DataComponents.WEAPON.codecOrThrow(), ops, weapon, BuiltInRegistries.ITEM.getKey(stack.getItem())).ifPresent(j -> out.add("minecraft:weapon", j));
        }
        var modifiers = stack.get(DataComponents.ATTRIBUTE_MODIFIERS);
        if (modifiers != null && !modifiers.modifiers().isEmpty()) {
            written(DataComponents.ATTRIBUTE_MODIFIERS.codecOrThrow(), ops, modifiers, BuiltInRegistries.ITEM.getKey(stack.getItem())).ifPresent(j -> out.add("minecraft:attribute_modifiers", j));
        }
        addComponent(out, ops, stack, DataComponents.REPAIRABLE);
        addComponent(out, ops, stack, DataComponents.PROVIDES_BANNER_PATTERNS);
        addComponent(out, ops, stack, DataComponents.DYE);
        addComponent(out, ops, stack, DataComponents.PROVIDES_TRIM_MATERIAL);
        addComponent(out, ops, stack, DataComponents.WRITABLE_BOOK_CONTENT);
        return out;
    }

    /**
     * All of the item's own components as the codecs write them, by id, but for those every item
     * has with the same value, and a model that is the item's id.
     */
    private static JsonObject ownComponents(ItemStack stack) {
        JsonObject out = new JsonObject();
        var ops = Rdk.server.registryAccess().createSerializationContext(com.mojang.serialization.JsonOps.INSTANCE);
        var id = BuiltInRegistries.ITEM.getKey(stack.getItem());
        for (net.minecraft.core.component.TypedDataComponent<?> c : stack.getPrototype()) {
            boolean common = c.value().equals(DataComponents.COMMON_ITEM_COMPONENTS.get(c.type()));
            boolean model = c.type() == DataComponents.ITEM_MODEL && c.value().equals(id);
            if (c.type().codec() != null && !common && !model) {
                String key = BuiltInRegistries.DATA_COMPONENT_TYPE.getKey(c.type()).toString();
                c.encodeValue(ops).resultOrPartial(e -> Rdk.LOG.warn("{} of {}: {}", key, id, e)).ifPresent(j -> out.add(key, j));
            }
        }
        return out;
    }

    private static <T> void addComponent(JsonObject out, com.mojang.serialization.DynamicOps<JsonElement> ops, ItemStack stack, net.minecraft.core.component.DataComponentType<T> type) {
        T value = stack.get(type);
        if (value != null) {
            written(type.codecOrThrow(), ops, value, BuiltInRegistries.ITEM.getKey(stack.getItem()))
                .ifPresent(j -> out.add(BuiltInRegistries.DATA_COMPONENT_TYPE.getKey(type).toString(), j));
        }
    }

    private static JsonElement cookingFuel(ItemStack stack) {
        return stack.has(DataComponents.COOKING_FUEL) ? new CookProbe().read(stack) : com.google.gson.JsonNull.INSTANCE;
    }

    /** The uses and speed multiplier its {@code BREWING_FUEL} gives a brewing stand, or null. */
    private static JsonElement brewingFuel(ItemStack stack) {
        var fuel = stack.get(DataComponents.BREWING_FUEL);
        return fuel == null ? com.google.gson.JsonNull.INSTANCE : new FuelProbe().read(fuel);
    }

    private static JsonArray recipes() {
        var ops = Rdk.server.registryAccess().createSerializationContext(com.mojang.serialization.JsonOps.INSTANCE);
        JsonArray out = new JsonArray();
        for (var h : Rdk.server.getRecipeManager().getRecipes()) {
            var type = h.value().getType();
            if (type != net.minecraft.world.item.crafting.RecipeType.CRAFTING
                && type != net.minecraft.world.item.crafting.RecipeType.BREWING
                && type != net.minecraft.world.item.crafting.RecipeType.SMELTING
                && type != net.minecraft.world.item.crafting.RecipeType.BLASTING
                && type != net.minecraft.world.item.crafting.RecipeType.SMOKING
                && type != net.minecraft.world.item.crafting.RecipeType.CAMPFIRE_COOKING
                && type != net.minecraft.world.item.crafting.RecipeType.STONECUTTING
                && type != net.minecraft.world.item.crafting.RecipeType.SMITHING) {
                continue;
            }
            var json = written(net.minecraft.world.item.crafting.Recipe.DIRECT_CODEC, ops, h.value(), h.id().identifier());
            JsonObject r = json.isPresent() && json.get().isJsonObject() ? json.get().getAsJsonObject() : new JsonObject();
            r.addProperty("id", h.id().identifier().toString());
            out.add(r);
        }
        return out;
    }

    /**
     * How a dispenser fires the item: the {@code dispense_behavior} element its component names,
     * such as {@code minecraft:boat}, or empty for an item without the component.
     */
    private static String dispense(ItemStack stack) {
        var behaviours = stack.get(DataComponents.DISPENSE_BEHAVIOR);
        return behaviours == null ? "" : behaviours.getRegisteredName();
    }

    /** Face masks seen so far, interned: each is 16 rows of 16 bits on the sixteenth grid. */
    static final List<List<Integer>> FACES = new ArrayList<>();
    private static final Map<List<Integer>, Integer> FACE_IDS = new java.util.HashMap<>();

    /** Collision box lists seen so far, interned: six numbers per box, min x y z then max x y z. */
    static final List<List<Double>> BOXES = new ArrayList<>();
    private static final Map<List<Double>, Integer> BOX_IDS = new java.util.HashMap<>();

    /**
     * The collision shape as fluids see it (`FlowingFluid.canPassThroughWall`): `[kind, faces...]`,
     * kind 0 for `Shapes.empty()`, 1 for `Shapes.block()`, else 2 followed by six face masks by
     * direction, each the shape's layer touching that side, as an index into `FACES`, then the
     * shape's boxes for entities to collide with, as an index into `BOXES`.
     */
    private static JsonArray collision(BlockState s) {
        JsonArray a = new JsonArray();
        VoxelShape shape;
        try {
            shape = s.getCollisionShape(EmptyBlockGetter.INSTANCE, BlockPos.ZERO);
        } catch (RuntimeException e) {
            shape = Shapes.empty();
        }
        if (shape == Shapes.empty()) {
            a.add(0);
            return a;
        }
        if (shape == Shapes.block()) {
            a.add(1);
            return a;
        }
        a.add(2);
        List<net.minecraft.world.phys.AABB> boxes = shape.toAabbs();
        for (Direction d : Direction.values()) {
            a.add(faceId(boxes, d));
        }
        List<Double> flat = new ArrayList<>();
        for (net.minecraft.world.phys.AABB b : boxes) {
            flat.addAll(List.of(b.minX, b.minY, b.minZ, b.maxX, b.maxY, b.maxZ));
        }
        a.add(BOX_IDS.computeIfAbsent(flat, f -> {
            BOXES.add(f);
            return BOXES.size() - 1;
        }));
        return a;
    }

    /** Whether a box touching side `d` covers the point (u, v) of that side's plane. */
    private static boolean covers(List<net.minecraft.world.phys.AABB> boxes, Direction d, double u, double v) {
        Direction.Axis axis = d.getAxis();
        boolean positive = d.getAxisDirection() == Direction.AxisDirection.POSITIVE;
        for (net.minecraft.world.phys.AABB b : boxes) {
            boolean touches = positive ? Math.abs(b.max(axis) - 1) < 1e-7 : Math.abs(b.min(axis)) < 1e-7;
            if (!touches) {
                continue;
            }
            // (u, v) runs over the other two axes in x, y, z order.
            double[] lo = {b.minX, b.minY, b.minZ};
            double[] hi = {b.maxX, b.maxY, b.maxZ};
            int[] other = axis == Direction.Axis.X ? new int[] {1, 2} : axis == Direction.Axis.Y ? new int[] {0, 2} : new int[] {0, 1};
            if (lo[other[0]] <= u && u <= hi[other[0]] && lo[other[1]] <= v && v <= hi[other[1]]) {
                return true;
            }
        }
        return false;
    }

    /** WallBlock's test shapes, read once: the post, then north, east, south and west sides. */
    private static final VoxelShape[] WALL_TESTS = wallTests();

    @SuppressWarnings("unchecked")
    private static VoxelShape[] wallTests() {
        try {
            Field post = WallBlock.class.getDeclaredField("TEST_SHAPE_POST");
            Field sides = WallBlock.class.getDeclaredField("TEST_SHAPES_WALL");
            post.setAccessible(true);
            sides.setAccessible(true);
            Map<Direction, VoxelShape> m = (Map<Direction, VoxelShape>) sides.get(null);
            return new VoxelShape[] {(VoxelShape) post.get(null), m.get(Direction.NORTH), m.get(Direction.EAST),
                m.get(Direction.SOUTH), m.get(Direction.WEST)};
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
    }

    /** Which wall test shapes the bottom face of the state's collision shape covers, as bits. */
    private static int cover(BlockState s) {
        VoxelShape bottom;
        try {
            bottom = s.getCollisionShape(EmptyBlockGetter.INSTANCE, BlockPos.ZERO).getFaceShape(Direction.DOWN);
        } catch (RuntimeException e) {
            return 0;
        }
        int bits = 0;
        for (int i = 0; i < WALL_TESTS.length; i++) {
            if (!Shapes.joinIsNotEmpty(WALL_TESTS[i], bottom, BooleanOp.ONLY_FIRST)) {
                bits |= 1 << i;
            }
        }
        return bits;
    }

    private interface Bool {
        boolean get();
    }

    private interface Int {
        int get();
    }

    /** Some states need a real world to answer; in an empty one they may throw. */
    private static boolean safe(Bool f) {
        try {
            return f.get();
        } catch (RuntimeException e) {
            return false;
        }
    }

    private static int safeInt(Int f, int fallback) {
        try {
            return f.get();
        } catch (RuntimeException e) {
            return fallback;
        }
    }

    /** The block's own settings: delays, stickiness, weights, the door and button type. */
    private static JsonObject fields(Block b) {
        JsonObject o = new JsonObject();
        for (Class<?> c = b.getClass(); c != null && c != BlockBehaviour.class; c = c.getSuperclass()) {
            for (Field f : c.getDeclaredFields()) {
                // Every block keeps its own default state; that says nothing.
                if (Modifier.isStatic(f.getModifiers()) || f.getName().equals("defaultBlockState")) {
                    continue;
                }
                try {
                    f.setAccessible(true);
                    add(o, f.getName(), f.get(b), 1);
                } catch (ReflectiveOperationException | RuntimeException e) {
                    // A field that cannot be read is simply left out.
                }
            }
        }
        return o;
    }

    private static void add(JsonObject o, String name, Object v, int depth) throws ReflectiveOperationException {
        if (v instanceof Number n) {
            o.addProperty(name, n);
        } else if (v instanceof Boolean x) {
            o.addProperty(name, x);
        } else if (v instanceof String s) {
            o.addProperty(name, s);
        } else if (v instanceof Enum<?> e) {
            o.addProperty(name, e.name().toLowerCase());
        } else if (v instanceof Block blk) {
            o.addProperty(name, BuiltInRegistries.BLOCK.getKey(blk).toString());
        } else if (v instanceof BlockState st) {
            // A default state is written as its block alone, so it reads like a block field.
            String id = BuiltInRegistries.BLOCK.getKey(st.getBlock()).toString();
            if (st != st.getBlock().defaultBlockState()) {
                StringBuilder sb = new StringBuilder(id).append('[');
                for (Property<?> p : st.getProperties()) {
                    if (sb.charAt(sb.length() - 1) != '[') {
                        sb.append(',');
                    }
                    sb.append(p.getName()).append('=').append(name(p, st.getValue(p)));
                }
                id = sb.append(']').toString();
            }
            o.addProperty(name, id);
        } else if (v instanceof net.minecraft.world.level.block.grower.TreeGrower g) {
            o.addProperty(name, treeGrowerName(g));
        } else if (v instanceof net.minecraft.tags.TagKey<?> t) {
            o.addProperty(name, "#" + t.location());
        } else if (v instanceof net.minecraft.resources.ResourceKey<?> k) {
            o.addProperty(name, k.identifier().toString());
        } else if (v != null && v.getClass().isRecord() && depth > 0) {
            JsonObject r = new JsonObject();
            for (RecordComponent rc : v.getClass().getRecordComponents()) {
                add(r, rc.getName(), rc.getAccessor().invoke(v), depth - 1);
            }
            o.add(name, r);
        }
    }
}

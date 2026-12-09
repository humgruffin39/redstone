package rdk;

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
import net.minecraft.world.level.material.FluidState;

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
        "shouldRedstoneWireConnectTo", "ownSignal");

    static final int AIR = 1, CONDUCTOR = 2, SIGNAL_SOURCE = 4, ANALOG = 8, BLOCK_ENTITY = 16, REPLACEABLE = 32,
        FLUID = 64, FULL_COLLISION = 128, OCCLUDES = 256, RANDOM_TICKS = 512, SOLID = 1024, EMPTY_COLLISION = 2048;

    private Registry() {}

    static JsonElement dump() {
        JsonObject o = new JsonObject();
        o.add("mods", mods());
        o.addProperty("redstone_experiments", Rdk.level().enabledFeatures().contains(FeatureFlags.REDSTONE_EXPERIMENTS));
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
            items.add(it);
        }
        o.add("items", items);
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

    private static JsonObject block(Block b) {
        JsonObject o = new JsonObject();
        o.addProperty("id", BuiltInRegistries.BLOCK.getKey(b).toString());
        JsonArray classes = new JsonArray();
        JsonArray overrides = new JsonArray();
        Set<String> seen = new HashSet<>();
        for (Class<?> c = b.getClass(); c != null && c != BlockBehaviour.class; c = c.getSuperclass()) {
            classes.add(c.getSimpleName());
            if (c == Block.class) {
                continue;
            }
            for (Method m : c.getDeclaredMethods()) {
                if (BEHAVIOUR.contains(m.getName()) && seen.add(m.getName())) {
                    overrides.add(m.getName());
                }
            }
        }
        o.add("classes", classes);
        o.add("overrides", overrides);
        o.add("fields", fields(b));
        o.addProperty("hardness", b.defaultDestroyTime());
        o.addProperty("item", BuiltInRegistries.ITEM.getKey(b.asItem()).toString());
        JsonArray tags = new JsonArray();
        b.builtInRegistryHolder().tags().map(t -> t.location().toString()).sorted().forEach(tags::add);
        o.add("tags", tags);
        o.addProperty("instrument", b.defaultBlockState().instrument().getSerializedName());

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

    @SuppressWarnings({"unchecked", "rawtypes"})
    private static String name(Property p, Object v) {
        return p.getName((Comparable) v);
    }

    /**
     * One state: `[values, flags, push, support, colour, light, weak, strong, analog, fluid]`.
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
        a.add(f.isEmpty() ? "" : BuiltInRegistries.FLUID.getKey(f.getType()) + ":" + f.getAmount());
        return a;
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
                if (Modifier.isStatic(f.getModifiers())) {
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
        } else if (v != null && v.getClass().isRecord() && depth > 0) {
            JsonObject r = new JsonObject();
            for (RecordComponent rc : v.getClass().getRecordComponents()) {
                add(r, rc.getName(), rc.getAccessor().invoke(v), depth - 1);
            }
            o.add(name, r);
        }
    }
}

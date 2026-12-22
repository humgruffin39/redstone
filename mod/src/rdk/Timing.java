package rdk;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonNull;
import com.google.gson.JsonObject;
import java.lang.management.GarbageCollectorMXBean;
import java.lang.management.ManagementFactory;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.core.BlockPos;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EntityType;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.block.entity.BlockEntityType;
import net.minecraft.world.level.levelgen.structure.BoundingBox;
import net.minecraft.world.level.material.Fluid;
import net.minecraft.world.ticks.LevelTicks;

/**
 * Times the parts of the bench dimension's tick, as the game runs them with the mods it has.
 *
 * Each part's time leaves out the parts inside it, so the parts add up to the whole tick. With
 * {@code detail} the neighbour updates are a part of their own, and every block entity, entity,
 * scheduled tick and block event is timed by itself, with all it sets off; reading the clock that
 * often costs time too, which `clock_ns` tells. While off, each hook costs one test.
 */
public final class Timing {
    public static final int OTHER = 0;
    public static final int BLOCK_TICKS = 1;
    public static final int FLUID_TICKS = 2;
    /** Random ticks, weather, spawning, and sending changes to players. */
    public static final int CHUNKS = 3;
    public static final int BLOCK_EVENTS = 4;
    public static final int ENTITIES = 5;
    public static final int BLOCK_ENTITIES = 6;
    public static final int NEIGHBOR_UPDATES = 7;

    private static final String[] PARTS = {
        "other", "block_ticks", "fluid_ticks", "chunks", "block_events", "entities", "block_entities", "neighbor_updates",
    };

    /** Mods that change how long the same work takes. */
    private static final List<String> MODS =
        List.of("lithium", "moonrise", "alternate-current", "c2me", "vmp", "noisium", "krypton", "servercore", "letmedespawn");

    /** Whether a measurement is under way; and whether the tick now running is part of it. */
    private static boolean on;
    private static boolean detail;
    private static boolean ticking;

    private static BoundingBox area;
    private static long[] spent = new long[PARTS.length];
    private static final int[] STACK = new int[256];
    private static int depth;
    private static long last;
    private static long began;

    private static List<long[]> samples = new ArrayList<>();
    private static long betweenAt;
    private static long between;

    private record Key(String kind, Object type, BlockPos pos) {}

    private static Map<Key, long[]> items = new HashMap<>();
    private static Key item;
    private static long itemAt;

    private static final com.sun.management.ThreadMXBean THREAD =
        (com.sun.management.ThreadMXBean) ManagementFactory.getThreadMXBean();
    private static final com.sun.management.OperatingSystemMXBean SYSTEM =
        (com.sun.management.OperatingSystemMXBean) ManagementFactory.getOperatingSystemMXBean();
    private static final List<GarbageCollectorMXBean> COLLECTORS = ManagementFactory.getGarbageCollectorMXBeans();
    private static long allocated;
    private static long collections;
    private static long collectionMs;
    private static long compileMs;
    /** The thread's time on a processor in the ticks timed, and as the tick now running began. */
    private static long cpu;
    private static long cpuFrom;
    private static long wallFrom;
    private static long wallTo;

    private Timing() {}

    /** Starts timing every game tick from now on: `{area, detail}`. */
    static JsonElement start(JsonObject req) {
        area = J.area(req.get("area"));
        detail = req.has("detail") && req.get("detail").getAsBoolean();
        TimingPlugin.loadTargets();
        samples = new ArrayList<>();
        items = new HashMap<>();
        between = 0;
        betweenAt = 0;
        collections = collections();
        collectionMs = collectionMs();
        compileMs = compileMs();
        cpu = 0;
        wallFrom = 0;
        ticking = false;
        // Both count from when they were last asked, or from up to half a second before on Windows.
        SYSTEM.getCpuLoad();
        SYSTEM.getProcessCpuLoad();
        on = true;
        return new JsonObject();
    }

    /** Stops timing and returns what was measured, in nanoseconds. */
    static JsonElement take() {
        on = false;
        ticking = false;
        double all = SYSTEM.getCpuLoad();
        double mine = SYSTEM.getProcessCpuLoad();
        JsonObject r = new JsonObject();
        JsonArray parts = new JsonArray();
        for (String p : PARTS) {
            parts.add(p);
        }
        r.add("parts", parts);
        // Each tick: the whole, each part, the bytes allocated, the collections since the last.
        JsonArray ticks = new JsonArray(samples.size());
        for (long[] s : samples) {
            JsonArray t = new JsonArray(s.length);
            for (long v : s) {
                t.add(v);
            }
            ticks.add(t);
        }
        r.add("ticks", ticks);
        JsonArray list = new JsonArray(items.size());
        for (Map.Entry<Key, long[]> e : items.entrySet()) {
            Key k = e.getKey();
            JsonArray i = new JsonArray();
            i.add(k.kind);
            i.add(name(k.type));
            if (k.pos == null) {
                i.add(JsonNull.INSTANCE);
            } else {
                i.add(J.arr(k.pos));
            }
            i.add(e.getValue()[0]);
            i.add(e.getValue()[1]);
            list.add(i);
        }
        r.add("items", list);
        r.addProperty("detail", detail);
        r.addProperty("between_ns", between);
        r.addProperty("clock_ns", clockCost());
        r.addProperty("wall_ns", wallTo - wallFrom);
        r.addProperty("cpu_ns", cpu);
        r.addProperty("gc_count", collections() - collections);
        r.addProperty("gc_ms", collectionMs() - collectionMs);
        r.addProperty("jit_ms", compileMs() - compileMs);
        // The part of all processors that other programs had, below 0 where the system does not tell.
        r.addProperty("others", all >= 0 && mine >= 0 ? Math.max(0, all - mine) : -1);
        r.addProperty("processors", Runtime.getRuntime().availableProcessors());
        r.addProperty("java", System.getProperty("java.vm.name") + " " + System.getProperty("java.version"));
        JsonObject mods = new JsonObject();
        for (String m : MODS) {
            FabricLoader.getInstance()
                .getModContainer(m)
                .ifPresent(c -> mods.addProperty(m, c.getMetadata().getVersion().getFriendlyString()));
        }
        r.add("mods", mods);
        JsonArray missing = new JsonArray();
        for (String m : TimingPlugin.missing()) {
            missing.add(m);
        }
        r.add("missing", missing);
        samples = new ArrayList<>();
        items = new HashMap<>();
        return r;
    }

    private static String name(Object type) {
        return switch (type) {
            case Block b -> BuiltInRegistries.BLOCK.getKey(b).toString();
            case Fluid f -> BuiltInRegistries.FLUID.getKey(f).toString();
            case EntityType<?> e -> EntityType.getKey(e).toString();
            case BlockEntityType<?> b -> BuiltInRegistries.BLOCK_ENTITY_TYPE.getKey(b).toString();
            default -> type.toString();
        };
    }

    /** What reading the clock once costs, from many readings in a row. */
    private static double clockCost() {
        int n = 200_000;
        long from = System.nanoTime();
        long sink = 0;
        for (int i = 0; i < n; i++) {
            sink ^= System.nanoTime();
        }
        long to = System.nanoTime();
        return sink == 1 ? 0 : (double) (to - from) / n;
    }

    private static long collections() {
        long n = 0;
        for (GarbageCollectorMXBean g : COLLECTORS) {
            n += Math.max(0, g.getCollectionCount());
        }
        return n;
    }

    private static long collectionMs() {
        long n = 0;
        for (GarbageCollectorMXBean g : COLLECTORS) {
            n += Math.max(0, g.getCollectionTime());
        }
        return n;
    }

    private static long compileMs() {
        var jit = ManagementFactory.getCompilationMXBean();
        return jit == null || !jit.isCompilationTimeMonitoringSupported() ? 0 : jit.getTotalCompilationTime();
    }

    private static long seenCollections;

    public static void tickStart(ServerLevel level) {
        if (!on || level != Rdk.level() || !level.tickRateManager().runsNormally()) {
            return;
        }
        spent = new long[PARTS.length];
        depth = 0;
        STACK[0] = OTHER;
        item = null;
        if (wallFrom == 0) {
            wallFrom = System.nanoTime();
        }
        seenCollections = collections();
        allocated = THREAD.getCurrentThreadAllocatedBytes();
        ticking = true;
        cpuFrom = THREAD.getCurrentThreadCpuTime();
        began = System.nanoTime();
        last = began;
    }

    public static void tickEnd(ServerLevel level) {
        if (!ticking || level != Rdk.level()) {
            return;
        }
        long now = System.nanoTime();
        ticking = false;
        spent[STACK[depth]] += now - last;
        cpu += THREAD.getCurrentThreadCpuTime() - cpuFrom;
        long bytes = THREAD.getCurrentThreadAllocatedBytes() - allocated;
        long[] s = new long[PARTS.length + 3];
        s[0] = now - began;
        System.arraycopy(spent, 0, s, 1, PARTS.length);
        s[PARTS.length + 1] = bytes;
        s[PARTS.length + 2] = collections() - seenCollections;
        samples.add(s);
        wallTo = System.nanoTime();
    }

    public static void enter(int part) {
        if (!ticking || depth + 1 >= STACK.length) {
            return;
        }
        long now = System.nanoTime();
        spent[STACK[depth]] += now - last;
        STACK[++depth] = part;
        last = now;
    }

    /** The scheduled ticks of blocks or fluids; both kinds run through one class. */
    public static void ticks(LevelTicks<?> list) {
        if (ticking) {
            enter(list == Rdk.level().getFluidTicks() ? FLUID_TICKS : BLOCK_TICKS);
        }
    }

    public static void leave() {
        if (!ticking || depth == 0) {
            return;
        }
        long now = System.nanoTime();
        spent[STACK[depth--]] += now - last;
        last = now;
    }

    /** Neighbour updates: a part of the tick with `detail`, and what a click or command set off outside one. */
    public static void updatesStart() {
        if (ticking) {
            if (detail) {
                enter(NEIGHBOR_UPDATES);
            }
        } else if (on) {
            betweenAt = System.nanoTime();
        }
    }

    public static void updatesEnd() {
        if (ticking) {
            if (detail) {
                leave();
            }
        } else if (on && betweenAt != 0) {
            between += System.nanoTime() - betweenAt;
            betweenAt = 0;
        }
    }

    private static void itemStart(String kind, Object type, BlockPos pos) {
        BlockPos at = area.isInside(pos) ? pos.immutable() : null;
        item = new Key(kind, type, at);
        itemAt = System.nanoTime();
    }

    public static void itemEnd() {
        if (item == null) {
            return;
        }
        long ns = System.nanoTime() - itemAt;
        long[] n = items.computeIfAbsent(item, k -> new long[2]);
        n[0]++;
        n[1] += ns;
        item = null;
    }

    public static void blockTick(BlockPos pos, Block type) {
        if (ticking && detail) {
            itemStart("block_tick", type, pos);
        }
    }

    public static void fluidTick(BlockPos pos, Fluid type) {
        if (ticking && detail) {
            itemStart("fluid_tick", type, pos);
        }
    }

    public static void blockEvent(BlockPos pos, Block type) {
        if (ticking && detail) {
            itemStart("block_event", type, pos);
        }
    }

    public static void entity(Entity e) {
        if (ticking && detail) {
            itemStart("entity", e.getType(), e.blockPosition());
        }
    }

    public static void blockEntity(BlockEntity b) {
        if (ticking && detail) {
            itemStart("block_entity", b.getType(), b.getBlockPos());
        }
    }
}

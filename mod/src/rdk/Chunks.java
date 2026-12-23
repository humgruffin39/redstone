package rdk;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import it.unimi.dsi.fastutil.longs.LongOpenHashSet;
import it.unimi.dsi.fastutil.longs.LongSet;
import java.lang.reflect.Field;
import java.util.Collection;
import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.CompletableFuture;
import java.util.function.BooleanSupplier;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.core.BlockPos;
import net.minecraft.server.MinecraftServer;
import net.minecraft.server.level.ChunkHolder;
import net.minecraft.server.level.ChunkMap;
import net.minecraft.server.level.ChunkTaskDispatcher;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.server.level.ThreadedLevelLightEngine;
import net.minecraft.util.Util;
import net.minecraft.util.thread.ConsecutiveExecutor;
import net.minecraft.world.level.BlockGetter;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.chunk.LevelChunk;
import net.minecraft.world.level.chunk.status.ChunkStatus;
import net.minecraft.world.level.chunk.storage.EntityStorage;
import net.minecraft.world.level.entity.PersistentEntitySectionManager;

/**
 * Keeps every chunk the bench touches force-loaded and fully ticking.
 *
 * A forced chunk only reaches entity ticking after the chunk system has run, and a scheduled tick
 * in a chunk that is not yet block ticking waits a tick longer than it should. So every request
 * that adds chunks waits for them before it returns.
 *
 * Once a request sets them free, chunks load and unload as the game has it, by what `/forceload`,
 * players, portals and pearls ask for. What the game does on other threads is then waited for
 * between two ticks, there is always time to unload and to save, a tick counts as 50 ms, and a
 * frozen level does nothing at all, so that a run depends on its ticks alone. With Moonrise that
 * is Moonrise's chunk system, whose own threads are waited for in the same way.
 */
final class Chunks {
    /** Moonrise loads chunks and their entities in its own way. */
    private static final boolean MOONRISE = FabricLoader.getInstance().isModLoaded("moonrise");
    private static final Map<ServerLevel, LongSet> FORCED = new HashMap<>();
    private static final Map<ServerLevel, LongSet> PENDING = new HashMap<>();
    /** The chunks pasted into or cleared since their light was last waited for. */
    private static final Map<ServerLevel, LongSet> PASTED = new HashMap<>();

    /**
     * How long to wait, in ns, for what the game does on its other threads. A busy machine may give
     * those no time for minutes, so only what hangs takes this long.
     */
    private static final long PATIENCE = 600_000_000_000L;

    private static boolean free;
    /** The time in ms at the tick chunks were set free in, and that tick. */
    private static long since;
    private static long from;

    private Chunks() {}

    static boolean free() {
        return free;
    }

    /**
     * Sets chunks free, or with `free` false keeps them again as they are touched. The server saves
     * all after `autosave_in` ticks. Tells whether Moonrise loads the chunks.
     */
    static JsonElement free(JsonObject req) {
        MinecraftServer server = Rdk.server;
        // Saving must not see the time go back where chunks were free already.
        long now = Math.max(Util.getMillis(), millis(0));
        free = J.bool(req, "free", true);
        if (!free) {
            return new JsonObject();
        }
        FORCED.forEach((level, chunks) -> chunks.forEach(key -> level.setChunkForced(ChunkPos.getX(key), ChunkPos.getZ(key), false)));
        FORCED.clear();
        PENDING.clear();
        PASTED.clear();
        since = now;
        from = Rdk.ticks;
        server.getAllLevels().forEach(level -> level.noSave = false);
        setAutosave(J.integer(req, "autosave_in", 6000));
        quiesce();
        JsonObject o = new JsonObject();
        o.addProperty("moonrise", MOONRISE);
        return o;
    }

    /** `Util.getMillis` as saving chunks sees it. */
    static long millis(long real) {
        return free ? since + (Rdk.ticks - from) * 50 : real;
    }

    /** Takes back a frozen tick from the time until the server saves all. */
    static void frozenTick() {
        if (free) {
            setAutosave((int) read(MinecraftServer.class, "ticksUntilAutosave", Rdk.server) + 1);
        }
    }

    private static void setAutosave(int ticks) {
        try {
            field(MinecraftServer.class, "ticksUntilAutosave").setInt(Rdk.server, ticks);
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
    }

    private static Field field(Class<?> of, String name) throws ReflectiveOperationException {
        Field f = of.getDeclaredField(name);
        f.setAccessible(true);
        return f;
    }

    private static Object read(Class<?> of, String name, Object from) {
        try {
            return field(of, name).get(from);
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
    }

    /** The loading level of the chunk at `at`, 45 where there is none, as the simulator tells it. */
    static JsonElement level(JsonObject req) {
        long key = ChunkPos.pack(req.getAsJsonArray("at").get(0).getAsInt(), req.getAsJsonArray("at").get(1).getAsInt());
        JsonObject o = new JsonObject();
        if (MOONRISE) {
            o.addProperty("level", Rdk.level().getChunkSource().chunkMap.getDistanceManager().getChunkLevel(key, false));
            return o;
        }
        ChunkHolder holder = holders(Rdk.level()).get(key);
        o.addProperty("level", holder == null ? 45 : Math.min(holder.getTicketLevel(), 45));
        return o;
    }

    /**
     * What to read the block at `p` from, or null where nothing is loaded. With chunks free that is
     * the chunk itself: `Level.getBlockState` would add a ticket and so keep the chunk loaded.
     */
    static BlockGetter look(ServerLevel level, BlockPos p) {
        if (!level.isLoaded(p)) {
            return null;
        }
        if (free && MOONRISE) {
            // Moonrise asks for no ticket where the chunk is there.
            return level.getChunkSource().getChunkNow(p.getX() >> 4, p.getZ() >> 4);
        }
        return free ? (LevelChunk) holders(level).get(ChunkPos.pack(p)).getChunkIfPresent(ChunkStatus.FULL) : level;
    }

    @SuppressWarnings("unchecked")
    private static Map<Long, ChunkHolder> holders(ServerLevel level) {
        return (Map<Long, ChunkHolder>) read(ChunkMap.class, "visibleChunkMap", level.getChunkSource().chunkMap);
    }

    /** Waits, with chunks free, until nothing the game's other threads do for chunks is left. */
    static void quiesce() {
        if (!free) {
            return;
        }
        long deadline = System.nanoTime() + PATIENCE;
        // A task that is running is in no queue, so a few looks must find nothing.
        for (int quiet = 0; quiet < 3;) {
            boolean busy = false;
            for (ServerLevel level : Rdk.server.getAllLevels()) {
                while (level.getChunkSource().pollTask()) {
                    busy = true;
                }
                if (!MOONRISE) {
                    readEntities(level);
                }
                busy |= !busy(level).isEmpty();
            }
            quiet = busy ? 0 : quiet + 1;
            if (System.nanoTime() > deadline) {
                StringBuilder left = new StringBuilder();
                Rdk.server.getAllLevels().forEach(level -> left.append(busy(level)));
                throw new IllegalStateException("chunks were still loading after 10 minutes:" + left);
            }
            try {
                Thread.sleep(1);
            } catch (InterruptedException e) {
                throw new IllegalStateException(e);
            }
        }
    }

    /**
     * Turns the entities read from the disk into entities. The game does so in a task of the
     * server thread, which gets to none while it waits here.
     */
    private static PersistentEntitySectionManager<?> readEntities(ServerLevel level) {
        var entities = (PersistentEntitySectionManager<?>) read(ServerLevel.class, "entityManager", level);
        Object storage = read(PersistentEntitySectionManager.class, "permanentStorage", entities);
        ((ConsecutiveExecutor) read(EntityStorage.class, "entityDeserializerQueue", storage)).runAll();
        return entities;
    }

    /** What is left to do for the chunks of a level, by dimension and chunk; empty if nothing is. */
    private static String busy(ServerLevel level) {
        if (MOONRISE) {
            return busyWithMoonrise(level);
        }
        ChunkMap map = level.getChunkSource().chunkMap;
        StringBuilder left = new StringBuilder();
        if (level.getChunkSource().getLightEngine().hasLightWork()) {
            left.append(" light work;");
        }
        for (String name : new String[] {"worldgenTaskDispatcher", "lightTaskDispatcher"}) {
            if (((ChunkTaskDispatcher) read(ChunkMap.class, name, map)).hasWork()) {
                left.append(' ').append(name).append(" has work;");
            }
        }
        for (Map.Entry<Long, ChunkHolder> e : holders(level).entrySet()) {
            if (!e.getValue().isReadyForSaving()) {
                some(left, level, e.getKey());
            }
        }
        Object entities = read(ServerLevel.class, "entityManager", level);
        Map<?, ?> statuses = (Map<?, ?>) read(entities.getClass(), "chunkLoadStatuses", entities);
        int arrived = ((Collection<?>) read(entities.getClass(), "loadingInbox", entities)).size();
        long pending = statuses.values().stream().filter(s -> s.toString().equals("PENDING")).count();
        if (pending > arrived) {
            left.append(" the entities of ").append(pending).append(" chunks are awaited and ").append(arrived).append(" are there:");
            statuses.forEach((key, s) -> {
                if (s.toString().equals("PENDING")) {
                    some(left, level, (Long) key);
                }
            });
        }
        return left.isEmpty() ? "" : " [" + level.dimension().identifier() + "]" + left;
    }

    /** The same for the holders Moonrise keeps, whose classes the bench is not built against. */
    private static String busyWithMoonrise(ServerLevel level) {
        StringBuilder left = new StringBuilder();
        if (level.getChunkSource().getLightEngine().hasLightWork()) {
            left.append(" light work;");
        }
        try {
            Object scheduler = level.getClass().getMethod("moonrise$getChunkTaskScheduler").invoke(level);
            Object manager = scheduler.getClass().getField("chunkHolderManager").get(scheduler);
            for (Object holder : (Collection<?>) manager.getClass().getMethod("getChunkHolders").invoke(manager)) {
                Class<?> of = holder.getClass();
                boolean works = (boolean) of.getMethod("hasGenerationTask").invoke(holder);
                for (String task : new String[] {"getRequestedGenStatus", "getEntityDataLoadTask", "getPoiDataLoadTask"}) {
                    works |= of.getMethod(task).invoke(holder) != null;
                }
                if (works && left.length() < 1500) {
                    left.append(' ').append(holder).append(';');
                }
            }
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
        return left.isEmpty() ? "" : " [" + level.dimension().identifier() + "]" + left;
    }

    /** Adds how far a chunk has come, unless a lot is said already. */
    private static void some(StringBuilder to, ServerLevel level, long key) {
        if (to.length() > 1500) {
            return;
        }
        to.append(" chunk ").append(ChunkPos.getX(key)).append(',').append(ChunkPos.getZ(key));
        ChunkHolder holder = MOONRISE ? null : holders(level).get(key);
        if (holder != null) {
            to.append(" level ").append(holder.getTicketLevel())
                .append(" status ").append(holder.getLatestStatus())
                .append(" full ").append(holder.getFullChunkFuture().isDone())
                .append(" ticking ").append(holder.getTickingChunkFuture().isDone())
                .append(" entity ticking ").append(holder.getEntityTickingChunkFuture().isDone())
                .append(" savable ").append(holder.isReadyForSaving());
        } else if (!MOONRISE) {
            to.append(" without a holder");
        }
        to.append(" simulated ").append(level.shouldTickBlocksAt(key))
            .append(" entities ").append(level.areEntitiesLoaded(key)).append(';');
    }

    static void ensure(ServerLevel level, BlockPos p) {
        if (free) {
            return;
        }
        long key = ChunkPos.pack(p);
        if (FORCED.computeIfAbsent(level, l -> new LongOpenHashSet()).add(key)) {
            level.setChunkForced(ChunkPos.getX(key), ChunkPos.getZ(key), true);
            PENDING.computeIfAbsent(level, l -> new LongOpenHashSet()).add(key);
        }
    }

    /** Waits until every chunk added since the last call ticks blocks and entities. */
    static void settle() {
        PENDING.forEach(Chunks::settle);
        PENDING.clear();
    }

    private static void settle(ServerLevel level, LongSet pending) {
        long deadline = System.nanoTime() + PATIENCE;
        while (true) {
            level.getChunkSource().tick(() -> false, false);
            while (level.getChunkSource().pollTask()) {}
            if (!MOONRISE) {
                // `ServerLevel.tick` would add them to the level, but no tick runs while this waits.
                readEntities(level).processPendingLoads();
            }
            pending.removeIf(key -> level.isPositionTickingWithEntitiesLoaded(key)
                && level.areEntitiesActuallyLoadedAndTicking(new ChunkPos(ChunkPos.getX(key), ChunkPos.getZ(key))));
            if (pending.isEmpty()) {
                return;
            }
            if (System.nanoTime() > deadline) {
                StringBuilder left = new StringBuilder();
                pending.forEach(key -> some(left, level, key));
                throw new IllegalStateException(
                    pending.size() + " chunks did not start ticking: [" + level.dimension().identifier() + "]" + left);
            }
            Thread.onSpinWait();
        }
    }

    static void pasted(ServerLevel level, BlockPos p) {
        if (free) {
            return;
        }
        PASTED.computeIfAbsent(level, l -> new LongOpenHashSet()).add(ChunkPos.pack(p));
    }

    /**
     * Waits until the light of every paste is worked out. The game does that beside its ticks, so
     * a daylight detector in a large paste would else read whatever light is there by then.
     */
    static void settleLight() {
        PASTED.forEach(Chunks::settleLight);
        PASTED.clear();
    }

    private static void settleLight(ServerLevel level, LongSet chunks) {
        ThreadedLevelLightEngine light = level.getChunkSource().getLightEngine();
        try {
            CompletableFuture<?>[] done = chunks.longStream()
                .mapToObj(key -> light.waitForPendingTasks(ChunkPos.getX(key), ChunkPos.getZ(key)))
                .toArray(CompletableFuture[]::new);
            await(level, CompletableFuture.allOf(done)::isDone);
        } catch (UnsupportedOperationException e) {
            // Moonrise has no such wait. Its queue is empty once the last task has begun; a second
            // task for a chunk only begins when the first is over, so then all of the first are.
            await(level, () -> !light.hasLightWork());
            chunks.forEach(key -> light.checkBlock(new BlockPos(ChunkPos.getX(key) << 4, level.getMinY(), ChunkPos.getZ(key) << 4)));
            await(level, () -> !light.hasLightWork());
        }
    }

    private static void await(ServerLevel level, BooleanSupplier done) {
        long deadline = System.nanoTime() + PATIENCE;
        while (!done.getAsBoolean()) {
            while (level.getChunkSource().pollTask()) {}
            if (System.nanoTime() > deadline) {
                throw new IllegalStateException("the light of a paste was not worked out in 10 minutes");
            }
            Thread.onSpinWait();
        }
    }
}

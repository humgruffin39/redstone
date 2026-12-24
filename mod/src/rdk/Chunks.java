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
 * Keeps every chunk the bench touches force-loaded until a request sets chunks free. A scheduled tick in
 * a chunk that is not block ticking yet runs late, so a request waits for the chunks it adds.
 *
 * Free chunks load and unload as the game has it. So that a run depends on its ticks alone, the game's
 * other threads are then waited for between ticks, there is always time to unload and save, a tick
 * counts as 50 ms, and a frozen level does nothing.
 */
final class Chunks {
    /** Moonrise replaces the chunk system, with threads of its own. */
    private static final boolean MOONRISE = FabricLoader.getInstance().isModLoaded("moonrise");
    private static final Map<ServerLevel, LongSet> FORCED = new HashMap<>();
    private static final Map<ServerLevel, LongSet> PENDING = new HashMap<>();
    /** The chunks pasted into or cleared since their light was last waited for. */
    private static final Map<ServerLevel, LongSet> PASTED = new HashMap<>();

    /** In ns. A busy machine may give the other threads no time for minutes, so only a hang takes this long. */
    private static final long PATIENCE = 600_000_000_000L;

    private static boolean free;
    /** The time in ms when chunks were set free. {@code from} is the tick then. */
    private static long since;
    private static long from;

    private Chunks() {}

    static boolean free() {
        return free;
    }

    /** The server saves everything after `autosave_in` ticks. */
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

    /** The game counts down to its autosave in frozen ticks too; this takes one back. */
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

    /** The chunk's loading level, 45 where there is none, as in the simulator. */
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
     * What to read the block at `p` from, or null where nothing is loaded. Free chunks are read directly:
     * `Level.getBlockState` would add a ticket and so keep the chunk loaded.
     */
    static BlockGetter look(ServerLevel level, BlockPos p) {
        if (!level.isLoaded(p)) {
            return null;
        }
        if (free && MOONRISE) {
            // Moonrise adds no ticket for a chunk that is there.
            return level.getChunkSource().getChunkNow(p.getX() >> 4, p.getZ() >> 4);
        }
        return free ? (LevelChunk) holders(level).get(ChunkPos.pack(p)).getChunkIfPresent(ChunkStatus.FULL) : level;
    }

    @SuppressWarnings("unchecked")
    private static Map<Long, ChunkHolder> holders(ServerLevel level) {
        return (Map<Long, ChunkHolder>) read(ChunkMap.class, "visibleChunkMap", level.getChunkSource().chunkMap);
    }

    static void quiesce() {
        if (!free) {
            return;
        }
        long deadline = System.nanoTime() + PATIENCE;
        // A running task is in no queue, so several looks in a row must find nothing.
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

    /** The game does this in a task of the server thread, which runs none while it waits here. */
    private static PersistentEntitySectionManager<?> readEntities(ServerLevel level) {
        var entities = (PersistentEntitySectionManager<?>) read(ServerLevel.class, "entityManager", level);
        Object storage = read(PersistentEntitySectionManager.class, "permanentStorage", entities);
        ((ConsecutiveExecutor) read(EntityStorage.class, "entityDeserializerQueue", storage)).runAll();
        return entities;
    }

    /** What is left to do for the level's chunks, or an empty string. */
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

    /** By reflection, as the bench is not built against Moonrise. */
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

    /** Adds how far a chunk has come, unless the message is long already. */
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
     * The game works light out beside its ticks, so a daylight detector in a large paste would otherwise
     * read whatever light is there by then.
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
            // Moonrise has no such wait. Its queue is empty once the last task has begun, and a second task
            // for a chunk begins only when the first is over, so then all of the first are done.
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

package rdk;

import it.unimi.dsi.fastutil.longs.LongOpenHashSet;
import it.unimi.dsi.fastutil.longs.LongSet;
import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.CompletableFuture;
import java.util.function.BooleanSupplier;
import net.minecraft.core.BlockPos;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.server.level.ThreadedLevelLightEngine;
import net.minecraft.world.level.ChunkPos;

/**
 * Keeps every chunk the bench touches force-loaded and fully ticking.
 *
 * A forced chunk only reaches entity ticking after the chunk system has run, and a scheduled tick
 * in a chunk that is not yet block ticking waits a tick longer than it should. So every request
 * that adds chunks waits for them before it returns.
 */
final class Chunks {
    private static final Map<ServerLevel, LongSet> FORCED = new HashMap<>();
    private static final LongSet PENDING = new LongOpenHashSet();
    /** The chunks pasted into or cleared since their light was last waited for. */
    private static final Map<ServerLevel, LongSet> PASTED = new HashMap<>();

    private Chunks() {}

    static void ensure(ServerLevel level, BlockPos p) {
        long key = ChunkPos.pack(p);
        if (FORCED.computeIfAbsent(level, l -> new LongOpenHashSet()).add(key)) {
            level.setChunkForced(ChunkPos.getX(key), ChunkPos.getZ(key), true);
            PENDING.add(key);
        }
    }

    /** Waits until every chunk added since the last call ticks blocks and entities. */
    static void settle(ServerLevel level) {
        if (PENDING.isEmpty()) {
            return;
        }
        long deadline = System.nanoTime() + 30_000_000_000L;
        while (true) {
            level.getChunkSource().tick(() -> false, false);
            while (level.getChunkSource().pollTask()) {}
            PENDING.removeIf(key -> level.isPositionTickingWithEntitiesLoaded(key)
                && level.areEntitiesActuallyLoadedAndTicking(new ChunkPos(ChunkPos.getX(key), ChunkPos.getZ(key))));
            if (PENDING.isEmpty()) {
                return;
            }
            if (System.nanoTime() > deadline) {
                throw new IllegalStateException(PENDING.size() + " chunks did not start ticking");
            }
            Thread.onSpinWait();
        }
    }

    static void pasted(ServerLevel level, BlockPos p) {
        PASTED.computeIfAbsent(level, l -> new LongOpenHashSet()).add(ChunkPos.pack(p));
    }

    /**
     * Waits until the light of every paste is worked out. The game does that beside its ticks, so
     * a daylight detector in a large paste would else read whatever light is there by then.
     */
    static void settleLight(ServerLevel level) {
        LongSet chunks = PASTED.remove(level);
        if (chunks == null) {
            return;
        }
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
        long deadline = System.nanoTime() + 60_000_000_000L;
        while (!done.getAsBoolean()) {
            while (level.getChunkSource().pollTask()) {}
            if (System.nanoTime() > deadline) {
                throw new IllegalStateException("the light of a paste was not worked out in a minute");
            }
            Thread.onSpinWait();
        }
    }
}

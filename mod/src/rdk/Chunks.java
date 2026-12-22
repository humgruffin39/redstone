package rdk;

import it.unimi.dsi.fastutil.longs.LongOpenHashSet;
import it.unimi.dsi.fastutil.longs.LongSet;
import java.util.HashMap;
import java.util.Map;
import net.minecraft.core.BlockPos;
import net.minecraft.server.level.ServerLevel;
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
}

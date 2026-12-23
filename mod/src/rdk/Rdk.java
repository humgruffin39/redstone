package rdk;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import java.util.concurrent.CompletableFuture;
import java.util.function.BooleanSupplier;
import net.minecraft.server.MinecraftServer;
import net.minecraft.server.ServerTickRateManager;
import net.minecraft.server.level.ServerLevel;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

/** Holds the bench's state on the server thread and counts the game ticks it runs. */
public final class Rdk {
    static final Logger LOG = LoggerFactory.getLogger("rdk");

    static MinecraftServer server;
    /** Game ticks run since the server started; the clock every trace is stamped with. */
    static long ticks;
    /** What the game is doing right now, for traces. */
    static String phase = "action";

    private static ServerLevel level;
    private static TickJob job;

    private Rdk() {}

    /** Called on the first server tick: the world is loaded and the server thread is ours. */
    public static void start(MinecraftServer s) {
        if (server != null) {
            return;
        }
        server = s;
        s.tickRateManager().setFrozen(true);
        s.addTickable(Rdk::afterTick);
        Control.start(s);
    }

    /** The dimension the bench works in: the overworld until a request chooses another. */
    static ServerLevel level() {
        return level == null ? server.overworld() : level;
    }

    static void enter(ServerLevel other) {
        level = other;
    }

    public static void beforeTick() {
        if (job != null) {
            Chunks.quiesce();
        }
        phase = "tick";
    }

    /** Whether a level does nothing this tick: it is frozen, and its chunks are free. */
    public static boolean still() {
        return Chunks.free() && !server.tickRateManager().runsNormally();
    }

    /** `haveTime` of a tick, which sprinting has none of: with chunks free there always is. */
    public static BooleanSupplier haveTime(BooleanSupplier real) {
        return Chunks.free() ? () -> true : real;
    }

    /** The time chunks are saved by. */
    public static long millis(long real) {
        return Chunks.millis(real);
    }

    public static void phase(String p) {
        phase = p;
    }

    /** Runs at the end of every server tick, frozen or not. */
    private static void afterTick() {
        ServerTickRateManager rate = server.tickRateManager();
        if (!rate.runsNormally()) {
            phase = "action";
            Chunks.frozenTick();
            return;
        }
        ticks++;
        phase = "action";
        TickJob j = job;
        if (j == null) {
            return;
        }
        j.ran++;
        if (j.sample != null) {
            j.sample.take(j.ran);
        }
        boolean met = j.until != null && j.until.getAsBoolean();
        if (met || j.ran >= j.n) {
            rate.stopSprinting(server.createCommandSourceStack());
            rate.setFrozen(true);
            job = null;
            JsonObject r = new JsonObject();
            r.addProperty("ran", j.ran);
            r.addProperty("met", met);
            r.addProperty("tick", ticks);
            if (j.sample != null) {
                r.add("samples", j.sample.taken);
            }
            j.done.complete(r);
        }
    }

    /**
     * Runs `n` game ticks as fast as the game can, stopping early once `until` holds, and looks at
     * the entities on the way where `sample` says to.
     */
    static void runTicks(int n, BooleanSupplier until, Ops.Sample sample, CompletableFuture<JsonElement> done) {
        if (job != null) {
            done.completeExceptionally(new IllegalStateException("already ticking"));
            return;
        }
        if (n <= 0 || until != null && until.getAsBoolean()) {
            JsonObject r = new JsonObject();
            r.addProperty("ran", 0);
            r.addProperty("met", until != null && n >= 0 && until.getAsBoolean());
            r.addProperty("tick", ticks);
            if (sample != null) {
                r.add("samples", sample.taken);
            }
            done.complete(r);
            return;
        }
        job = new TickJob(n, until, sample, done);
        server.tickRateManager().requestGameToSprint(n);
    }

    private static final class TickJob {
        final int n;
        final BooleanSupplier until;
        final Ops.Sample sample;
        final CompletableFuture<JsonElement> done;
        int ran;

        TickJob(int n, BooleanSupplier until, Ops.Sample sample, CompletableFuture<JsonElement> done) {
            this.n = n;
            this.until = until;
            this.sample = sample;
            this.done = done;
        }
    }
}

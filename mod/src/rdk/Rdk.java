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

    static ServerLevel level() {
        return server.overworld();
    }

    public static void beforeTick() {
        phase = "tick";
    }

    public static void phase(String p) {
        phase = p;
    }

    /** Runs at the end of every server tick, frozen or not. */
    private static void afterTick() {
        ServerTickRateManager rate = server.tickRateManager();
        if (!rate.runsNormally()) {
            phase = "action";
            return;
        }
        ticks++;
        phase = "action";
        TickJob j = job;
        if (j == null) {
            return;
        }
        j.ran++;
        boolean met = j.until != null && j.until.getAsBoolean();
        if (met || j.ran >= j.n) {
            rate.stopSprinting();
            rate.setFrozen(true);
            job = null;
            JsonObject r = new JsonObject();
            r.addProperty("ran", j.ran);
            r.addProperty("met", met);
            r.addProperty("tick", ticks);
            j.done.complete(r);
        }
    }

    /** Runs `n` game ticks as fast as the game can, stopping early once `until` holds. */
    static void runTicks(int n, BooleanSupplier until, CompletableFuture<JsonElement> done) {
        if (job != null) {
            done.completeExceptionally(new IllegalStateException("already ticking"));
            return;
        }
        if (n <= 0 || until != null && until.getAsBoolean()) {
            JsonObject r = new JsonObject();
            r.addProperty("ran", 0);
            r.addProperty("met", until != null && n >= 0 && until.getAsBoolean());
            r.addProperty("tick", ticks);
            done.complete(r);
            return;
        }
        job = new TickJob(n, until, done);
        server.tickRateManager().requestGameToSprint(n);
    }

    private static final class TickJob {
        final int n;
        final BooleanSupplier until;
        final CompletableFuture<JsonElement> done;
        int ran;

        TickJob(int n, BooleanSupplier until, CompletableFuture<JsonElement> done) {
            this.n = n;
            this.until = until;
            this.done = done;
        }
    }
}

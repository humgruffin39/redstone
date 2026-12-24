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

public final class Rdk {
    static final Logger LOG = LoggerFactory.getLogger("rdk");

    static MinecraftServer server;
    /** Game ticks run since the server started, not counting frozen ones. */
    static long ticks;
    /** The part of the tick the game is in, or `action` between ticks. */
    static String phase = "action";

    private static ServerLevel level;
    private static TickJob job;

    private Rdk() {}

    /** Called on every server tick; only the first, with the world loaded, does anything. */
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

    /** Whether a level does nothing this tick, which only holds for a frozen one with free chunks. */
    public static boolean still() {
        return Chunks.free() && !server.tickRateManager().runsNormally();
    }

    /** A sprinting tick has no time left, but free chunks need some to unload and save. */
    public static BooleanSupplier haveTime(BooleanSupplier real) {
        return Chunks.free() ? () -> true : real;
    }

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

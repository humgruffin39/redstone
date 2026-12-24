package rdk;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import java.util.ArrayList;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;
import net.minecraft.core.BlockPos;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.server.level.ServerPlayer;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.levelgen.structure.BoundingBox;

public final class Trace {
    private static final Map<ServerLevel, Watched> WATCHED = new IdentityHashMap<>();
    /** The ids of the entities that came out in another dimension, in order. */
    private static JsonArray crossed = new JsonArray();

    private Trace() {}

    private static final class Watched {
        final List<BoundingBox> areas = new ArrayList<>();
        JsonArray events = new JsonArray();
    }

    /** Stops watching the other dimensions unless `others` is true. */
    static JsonElement watch(JsonObject req) {
        if (!J.bool(req, "others", false)) {
            WATCHED.clear();
        }
        Watched w = new Watched();
        for (JsonElement a : req.getAsJsonArray("areas")) {
            w.areas.add(J.area(a));
        }
        WATCHED.put(Rdk.level(), w);
        return new JsonObject();
    }

    /** `[tick, phase, x, y, z, from, to]` for each change since the last call in this dimension. */
    static JsonElement take() {
        Watched w = WATCHED.get(Rdk.level());
        if (w == null) {
            return new JsonArray();
        }
        JsonArray out = w.events;
        w.events = new JsonArray();
        return out;
    }

    /** An entity is made anew in the dimension it goes to, but a player stays the same one. */
    public static void crossed(Entity e) {
        if (!(e instanceof ServerPlayer)) {
            crossed.add(e.getId());
        }
    }

    static JsonElement takeCrossed() {
        JsonArray out = crossed;
        crossed = new JsonArray();
        return out;
    }

    public static void record(ServerLevel level, BlockPos pos, BlockState from, BlockState to) {
        Watched w = WATCHED.get(level);
        if (w == null) {
            return;
        }
        for (BoundingBox b : w.areas) {
            if (b.isInside(pos)) {
                JsonArray e = new JsonArray();
                e.add("action".equals(Rdk.phase) ? Rdk.ticks : Rdk.ticks + 1);
                e.add(Rdk.phase);
                e.add(pos.getX());
                e.add(pos.getY());
                e.add(pos.getZ());
                e.add(J.name(from));
                e.add(J.name(to));
                w.events.add(e);
                return;
            }
        }
    }
}

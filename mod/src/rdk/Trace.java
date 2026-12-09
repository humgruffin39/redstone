package rdk;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import java.util.ArrayList;
import java.util.List;
import net.minecraft.core.BlockPos;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.levelgen.structure.BoundingBox;

/** Records every block change inside the watched areas, in the order the game makes them. */
public final class Trace {
    private static final List<BoundingBox> AREAS = new ArrayList<>();
    private static JsonArray events = new JsonArray();

    private Trace() {}

    static JsonElement watch(JsonObject req) {
        AREAS.clear();
        for (JsonElement a : req.getAsJsonArray("areas")) {
            AREAS.add(J.area(a));
        }
        events = new JsonArray();
        return new JsonObject();
    }

    /** Returns the changes recorded since the last call: `[tick, phase, x, y, z, from, to]` each. */
    static JsonElement take() {
        JsonArray out = events;
        events = new JsonArray();
        return out;
    }

    public static void record(ServerLevel level, BlockPos pos, BlockState from, BlockState to) {
        if (AREAS.isEmpty() || level != Rdk.level()) {
            return;
        }
        for (BoundingBox b : AREAS) {
            if (b.isInside(pos)) {
                JsonArray e = new JsonArray();
                e.add("action".equals(Rdk.phase) ? Rdk.ticks : Rdk.ticks + 1);
                e.add(Rdk.phase);
                e.add(pos.getX());
                e.add(pos.getY());
                e.add(pos.getZ());
                e.add(J.name(from));
                e.add(J.name(to));
                events.add(e);
                return;
            }
        }
    }
}

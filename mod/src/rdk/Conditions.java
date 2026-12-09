package rdk;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import java.util.ArrayList;
import java.util.List;
import java.util.function.BooleanSupplier;
import net.minecraft.core.BlockPos;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.world.entity.EntityType;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.AABB;

/**
 * Stop conditions for a run of ticks, checked after every tick.
 *
 * `{"at": pos, "is": pattern}`, `{"at": pos, "not": pattern}`, `{"at": pos, "changed": true}`,
 * `{"entity": id, "in": area, "count": n}`, and `{"all": [...]}` or `{"any": [...]}` of those.
 */
final class Conditions {
    private Conditions() {}

    static BooleanSupplier compile(JsonElement e) {
        JsonObject o = e.getAsJsonObject();
        if (o.has("all") || o.has("any")) {
            boolean all = o.has("all");
            List<BooleanSupplier> parts = new ArrayList<>();
            for (JsonElement p : o.getAsJsonArray(all ? "all" : "any")) {
                parts.add(compile(p));
            }
            return all
                ? () -> parts.stream().allMatch(BooleanSupplier::getAsBoolean)
                : () -> parts.stream().anyMatch(BooleanSupplier::getAsBoolean);
        }
        ServerLevel level = Rdk.level();
        if (o.has("entity")) {
            String id = o.get("entity").getAsString();
            EntityType<?> type = BuiltInRegistries.ENTITY_TYPE.getValue(Identifier.parse(id.contains(":") ? id : "minecraft:" + id));
            AABB box = J.aabb(J.area(o.get("in")));
            int count = J.integer(o, "count", 1);
            return () -> level.getEntities((net.minecraft.world.entity.Entity) null, box, x -> x.getType() == type).size() >= count;
        }
        BlockPos at = J.pos(o.get("at"));
        if (o.has("is")) {
            J.Pattern p = J.Pattern.parse(o.get("is").getAsString());
            return () -> p.matches(level.getBlockState(at));
        }
        if (o.has("not")) {
            J.Pattern p = J.Pattern.parse(o.get("not").getAsString());
            return () -> !p.matches(level.getBlockState(at));
        }
        if (o.has("changed")) {
            BlockState before = level.getBlockState(at);
            return () -> level.getBlockState(at) != before;
        }
        throw new IllegalArgumentException("unknown condition " + o);
    }
}

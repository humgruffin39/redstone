package rdk;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import net.minecraft.core.BlockPos;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.levelgen.structure.BoundingBox;
import net.minecraft.world.level.material.Fluid;
import net.minecraft.world.ticks.LevelChunkTicks;
import net.minecraft.world.ticks.LevelTicks;
import net.minecraft.world.ticks.ScheduledTick;
import rdk.mixin.LevelTicksAccess;

/**
 * Saved copies of an area that can be put back exactly: blocks, block entities, entities and the
 * pending scheduled ticks with their delays, priorities and order.
 */
final class Snapshots {
    private static final Map<Integer, Snapshot> SAVED = new HashMap<>();
    private static int next = 1;

    private Snapshots() {}

    private record Snapshot(
        BoundingBox box, BlockState[] states, Map<BlockPos, CompoundTag> blockEntities, List<CompoundTag> entities,
        List<ScheduledTick<Block>> blockTicks, List<ScheduledTick<Fluid>> fluidTicks, long time) {}

    static JsonElement take(BoundingBox box) {
        ServerLevel level = Rdk.level();
        BlockState[] states = new BlockState[box.getXSpan() * box.getYSpan() * box.getZSpan()];
        Map<BlockPos, CompoundTag> bes = new HashMap<>();
        int i = 0;
        for (BlockPos p : positions(box)) {
            states[i++] = level.getBlockState(p);
            BlockEntity be = level.getBlockEntity(p);
            if (be != null) {
                bes.put(p.immutable(), Ops.saveBlockEntity(level, be));
            }
        }
        List<CompoundTag> entities = new ArrayList<>();
        for (Entity e : level.getEntities((Entity) null, J.aabb(box), e -> !(e instanceof Player) && e.getVehicle() == null)) {
            entities.add(Ops.save(e));
        }
        int id = next++;
        SAVED.put(id, new Snapshot(box, states, bes, entities,
            pending(level.getBlockTicks(), box), pending(level.getFluidTicks(), box), level.getGameTime()));
        JsonObject o = new JsonObject();
        // "id" is the request's own number, so a snapshot goes by another name.
        o.addProperty("snapshot", id);
        return o;
    }

    static JsonElement restore(int id) {
        Snapshot s = SAVED.get(id);
        if (s == null) {
            throw new IllegalArgumentException("no snapshot " + id);
        }
        ServerLevel level = Rdk.level();
        for (Entity e : level.getEntities((Entity) null, J.aabb(s.box), e -> !(e instanceof Player))) {
            e.discard();
        }
        level.getBlockTicks().clearArea(s.box);
        level.getFluidTicks().clearArea(s.box);
        level.clearBlockEvents(s.box);
        int i = 0;
        for (BlockPos p : positions(s.box)) {
            level.setBlock(p, s.states[i++], Ops.SILENT);
        }
        s.blockEntities.forEach((p, tag) -> Ops.loadBlockEntity(level, p, tag));
        for (CompoundTag tag : s.entities) {
            Ops.spawn(level, tag.copy(), null);
        }
        long now = level.getGameTime();
        for (ScheduledTick<Block> t : s.blockTicks) {
            level.getBlockTicks().schedule(new ScheduledTick<>(t.type(), t.pos(), now + t.triggerTick() - s.time, t.priority(), level.nextSubTickCount()));
        }
        for (ScheduledTick<Fluid> t : s.fluidTicks) {
            level.getFluidTicks().schedule(new ScheduledTick<>(t.type(), t.pos(), now + t.triggerTick() - s.time, t.priority(), level.nextSubTickCount()));
        }
        return new JsonObject();
    }

    static JsonElement forget(int id) {
        SAVED.remove(id);
        return new JsonObject();
    }

    /** The pending scheduled ticks in an area, in the order the game will run them. */
    static JsonElement scheduled(BoundingBox box) {
        ServerLevel level = Rdk.level();
        long now = level.getGameTime();
        JsonArray out = new JsonArray();
        for (ScheduledTick<Block> t : pending(level.getBlockTicks(), box)) {
            out.add(describe(t, BuiltInRegistries.BLOCK.getKey(t.type()).toString(), now));
        }
        for (ScheduledTick<Fluid> t : pending(level.getFluidTicks(), box)) {
            out.add(describe(t, BuiltInRegistries.FLUID.getKey(t.type()).toString(), now));
        }
        return out;
    }

    private static JsonObject describe(ScheduledTick<?> t, String type, long now) {
        JsonObject o = new JsonObject();
        o.add("pos", J.arr(t.pos()));
        o.addProperty("type", type);
        o.addProperty("delay", t.triggerTick() - now);
        o.addProperty("priority", t.priority().getValue());
        return o;
    }

    @SuppressWarnings("unchecked")
    private static <T> List<ScheduledTick<T>> pending(LevelTicks<T> ticks, BoundingBox box) {
        List<ScheduledTick<T>> out = new ArrayList<>();
        for (LevelChunkTicks<T> c : ((LevelTicksAccess<T>) ticks).rdk$containers().values()) {
            c.getAll().filter(t -> box.isInside(t.pos())).forEach(out::add);
        }
        out.sort(ScheduledTick.DRAIN_ORDER);
        return out;
    }

    private static Iterable<BlockPos> positions(BoundingBox b) {
        List<BlockPos> out = new ArrayList<>();
        for (int y = b.minY(); y <= b.maxY(); y++) {
            for (int z = b.minZ(); z <= b.maxZ(); z++) {
                for (int x = b.minX(); x <= b.maxX(); x++) {
                    out.add(new BlockPos(x, y, z));
                }
            }
        }
        return out;
    }
}

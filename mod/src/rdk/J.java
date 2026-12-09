package rdk;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.mojang.brigadier.exceptions.CommandSyntaxException;
import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.io.UncheckedIOException;
import java.util.Base64;
import java.util.HashMap;
import java.util.Map;
import net.minecraft.commands.arguments.blocks.BlockStateParser;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.registries.Registries;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.NbtAccounter;
import net.minecraft.nbt.NbtIo;
import net.minecraft.nbt.TagParser;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.levelgen.structure.BoundingBox;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.Vec3;

/** Reading and writing the protocol's JSON values. */
final class J {
    private J() {}

    static BlockPos pos(JsonElement e) {
        JsonArray a = e.getAsJsonArray();
        return new BlockPos(a.get(0).getAsInt(), a.get(1).getAsInt(), a.get(2).getAsInt());
    }

    static Vec3 vec(JsonElement e) {
        JsonArray a = e.getAsJsonArray();
        return new Vec3(a.get(0).getAsDouble(), a.get(1).getAsDouble(), a.get(2).getAsDouble());
    }

    static BoundingBox area(JsonElement e) {
        JsonArray a = e.getAsJsonArray();
        return BoundingBox.fromCorners(pos(a.get(0)), pos(a.get(1)));
    }

    static AABB aabb(BoundingBox b) {
        return new AABB(b.minX(), b.minY(), b.minZ(), b.maxX() + 1, b.maxY() + 1, b.maxZ() + 1);
    }

    static JsonArray arr(BlockPos p) {
        JsonArray a = new JsonArray();
        a.add(p.getX());
        a.add(p.getY());
        a.add(p.getZ());
        return a;
    }

    static JsonArray arr(Vec3 v) {
        JsonArray a = new JsonArray();
        a.add(v.x);
        a.add(v.y);
        a.add(v.z);
        return a;
    }

    static Direction dir(JsonObject o, String key, Direction fallback) {
        if (!o.has(key)) {
            return fallback;
        }
        Direction d = Direction.byName(o.get(key).getAsString());
        if (d == null) {
            throw new IllegalArgumentException("unknown direction " + o.get(key));
        }
        return d;
    }

    static String str(JsonObject o, String key, String fallback) {
        return o.has(key) && !o.get(key).isJsonNull() ? o.get(key).getAsString() : fallback;
    }

    static boolean bool(JsonObject o, String key, boolean fallback) {
        return o.has(key) ? o.get(key).getAsBoolean() : fallback;
    }

    static int integer(JsonObject o, String key, int fallback) {
        return o.has(key) ? o.get(key).getAsInt() : fallback;
    }

    static BlockState state(String s) {
        try {
            return BlockStateParser.parseForBlock(Rdk.server.registryAccess().lookupOrThrow(Registries.BLOCK), s, false)
                .blockState();
        } catch (CommandSyntaxException e) {
            throw new IllegalArgumentException("bad block state " + s + ": " + e.getMessage());
        }
    }

    static String name(BlockState s) {
        return BlockStateParser.serialize(s);
    }

    /** A block id with some properties, as `minecraft:repeater[powered=true]`. */
    record Pattern(String id, Map<String, String> props) {
        static Pattern parse(String s) {
            int i = s.indexOf('[');
            String id = i < 0 ? s : s.substring(0, i);
            if (!id.contains(":")) {
                id = "minecraft:" + id;
            }
            Map<String, String> props = new HashMap<>();
            if (i >= 0) {
                for (String kv : s.substring(i + 1, s.length() - 1).split(",")) {
                    String[] p = kv.split("=", 2);
                    if (p.length == 2) {
                        props.put(p[0].trim(), p[1].trim());
                    }
                }
            }
            return new Pattern(id, props);
        }

        boolean matches(BlockState state) {
            String full = name(state);
            int i = full.indexOf('[');
            if (!(i < 0 ? full : full.substring(0, i)).equals(id)) {
                return false;
            }
            if (props.isEmpty()) {
                return true;
            }
            Map<String, String> have = parse(full).props();
            return props.entrySet().stream().allMatch(e -> e.getValue().equals(have.get(e.getKey())));
        }
    }

    static String b64(CompoundTag tag) {
        try {
            ByteArrayOutputStream bytes = new ByteArrayOutputStream();
            NbtIo.write(tag, new DataOutputStream(bytes));
            return Base64.getEncoder().encodeToString(bytes.toByteArray());
        } catch (IOException e) {
            throw new UncheckedIOException(e);
        }
    }

    static CompoundTag nbt(String b64) {
        try {
            byte[] bytes = Base64.getDecoder().decode(b64);
            return NbtIo.read(new DataInputStream(new ByteArrayInputStream(bytes)), NbtAccounter.unlimitedHeap());
        } catch (IOException e) {
            throw new UncheckedIOException(e);
        }
    }

    /** NBT given either as text (`snbt`) or as base64 binary (`nbt`), or an empty compound. */
    static CompoundTag nbtOf(JsonObject o) {
        if (o.has("nbt")) {
            return nbt(o.get("nbt").getAsString());
        }
        if (o.has("snbt")) {
            try {
                return TagParser.parseCompoundFully(o.get("snbt").getAsString());
            } catch (CommandSyntaxException e) {
                throw new IllegalArgumentException("bad SNBT: " + e.getMessage());
            }
        }
        return new CompoundTag();
    }
}

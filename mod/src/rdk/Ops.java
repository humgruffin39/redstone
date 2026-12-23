package rdk;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonNull;
import com.google.gson.JsonObject;
import com.google.gson.JsonPrimitive;
import java.lang.reflect.Field;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.function.BooleanSupplier;
import net.minecraft.SharedConstants;
import net.minecraft.commands.CommandSource;
import net.minecraft.commands.CommandSourceStack;
import net.minecraft.commands.functions.CommandFunction;
import net.minecraft.commands.functions.CommandParser;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.ListTag;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.network.chat.Component;
import net.minecraft.server.ServerFunctionLibrary;
import net.minecraft.server.ServerFunctionManager;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.server.level.ServerPlayer;
import net.minecraft.util.ProblemReporter;
import net.minecraft.util.datafix.DataFixTypes;
import net.minecraft.util.datafix.DataFixers;
import net.minecraft.world.clock.WorldClocks;
import net.minecraft.world.effect.MobEffectInstance;
import net.minecraft.world.effect.MobEffects;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EntitySpawnReason;
import net.minecraft.world.entity.EntitySpawnRequest;
import net.minecraft.world.entity.EntityType;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.entity.raid.Raid;
import net.minecraft.world.level.BlockGetter;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.EntityBlock;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.gamerules.GameRules;
import net.minecraft.world.level.levelgen.structure.BoundingBox;
import net.minecraft.world.level.levelgen.structure.Structure;
import net.minecraft.world.level.levelgen.structure.StructureStart;
import net.minecraft.world.level.levelgen.structure.pieces.PiecesContainer;
import net.minecraft.world.level.levelgen.structure.structures.NetherFortressPieces;
import net.minecraft.world.level.storage.TagValueInput;
import net.minecraft.world.level.storage.TagValueOutput;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.Vec3;

/** The protocol's operations. Every one runs on the server thread between ticks. */
final class Ops {
    /** Places without neighbour updates, shape updates, `onPlace` or drops: a paste. */
    static final int SILENT = Block.UPDATE_CLIENTS | Block.UPDATE_SKIP_ALL_SIDEEFFECTS;

    private Ops() {}

    static void dispatch(JsonObject req, CompletableFuture<JsonElement> done) {
        String op = req.get("op").getAsString();
        Causes.request();
        Chunks.quiesce();
        if (op.equals("tick")) {
            Chunks.settle();
            Chunks.settleLight();
            tick(req, done);
            return;
        }
        JsonElement result = switch (op) {
            case "hello" -> hello();
            case "start" -> start(req);
            case "registry" -> Registry.dump();
            case "set" -> set(req);
            case "get" -> get(req);
            case "clear" -> clear(req);
            case "watch" -> Trace.watch(req);
            case "trace" -> Trace.take();
            case "crossed" -> Trace.takeCrossed();
            case "causes_start" -> Causes.start(req);
            case "causes_take" -> Causes.take();
            case "scheduled" -> Snapshots.scheduled(J.area(req.get("area")));
            case "snapshot" -> Snapshots.take(J.area(req.get("area")));
            case "restore" -> Snapshots.restore(req.get("snapshot").getAsInt());
            case "forget" -> Snapshots.forget(req.get("snapshot").getAsInt());
            case "entities" -> entities(req);
            case "summon" -> summon(req);
            case "edit" -> edit(req);
            case "changed" -> changed(req);
            case "remove" -> remove(req);
            case "probe" -> probe(req);
            case "use" -> Actor.use(req);
            case "place" -> Actor.place(req);
            case "mine" -> Actor.mine(req);
            case "use_entity" -> Actor.useEntity(req);
            case "attack" -> Actor.attack(req);
            case "command" -> command(req);
            case "dimension" -> dimension(req);
            case "player" -> Actor.guest(req);
            case "act" -> Actor.act(req);
            case "open" -> Actor.open(req);
            case "function" -> function(req);
            case "raid" -> raid(req);
            case "structure" -> structure(req);
            case "upgrade" -> upgrade(req);
            case "timing_start" -> Timing.start(req);
            case "timing_take" -> Timing.take();
            case "free_chunks" -> Chunks.free(req);
            case "chunk" -> Chunks.level(req);
            case "stop" -> stop();
            default -> throw new IllegalArgumentException("unknown op " + op);
        };
        Chunks.settle();
        done.complete(result);
    }

    private static JsonElement hello() {
        JsonObject o = new JsonObject();
        o.addProperty("game", SharedConstants.getCurrentVersion().name());
        o.addProperty("tick", Rdk.ticks);
        o.addProperty("game_time", Rdk.level().getGameTime());
        o.addProperty("clock", Rdk.level().getOverworldClockTime());
        o.addProperty("data_version", SharedConstants.getCurrentVersion().dataVersion().version());
        o.addProperty("dimension", Rdk.level().dimension().identifier().toString());
        o.addProperty("frozen", Rdk.server.tickRateManager().isFrozen());
        // In the order they tick, which can differ from one start of the server to the next.
        JsonArray levels = new JsonArray();
        Rdk.server.getAllLevels().forEach(l -> levels.add(l.dimension().identifier().toString()));
        o.add("levels", levels);
        return o;
    }

    /** The game rule `random_tick_speed` as the server started with it, once a case has changed it. */
    private static Integer usualTickSpeed;

    /**
     * Sets what a case starts with: the overworld clock, with the sky as dark as that makes it, and
     * the game rule `random_tick_speed`, or the server's own where the request leaves it out. The
     * next entity's id is made a multiple of 240, as it picks the ticks a resting item moves in:
     * else two runs of one case could differ.
     */
    private static JsonElement start(JsonObject req) {
        ServerLevel level = Rdk.level();
        Rdk.server.clockManager().setTotalTicks(level.registryAccess().getOrThrow(WorldClocks.OVERWORLD), req.get("clock").getAsLong());
        Rdk.server.getAllLevels().forEach(ServerLevel::updateSkyBrightness);
        if (usualTickSpeed == null) {
            usualTickSpeed = level.getGameRules().get(GameRules.RANDOM_TICK_SPEED);
        }
        JsonElement speed = req.get("random_tick_speed");
        int n = speed == null || speed.isJsonNull() ? usualTickSpeed : speed.getAsInt();
        level.getGameRules().set(GameRules.RANDOM_TICK_SPEED, n, Rdk.server);
        // Fire burns only near a player, and the bench has none that counts.
        if (level.getGameRules().get(GameRules.FIRE_SPREAD_RADIUS_AROUND_PLAYER) > 0) {
            level.getGameRules().set(GameRules.FIRE_SPREAD_RADIUS_AROUND_PLAYER, -1, Rdk.server);
        }
        Trace.takeCrossed();
        try {
            Field counter = ServerLevel.class.getDeclaredField("ENTITY_COUNTER");
            counter.setAccessible(true);
            ((AtomicInteger) counter.get(null)).updateAndGet(last -> (last / 240 + 1) * 240 - 1);
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
        return new JsonObject();
    }

    /**
     * Brings a structure file (base64 NBT, as structure blocks save) from an older game version to
     * this one with the game's own data fixers, as loading an old structure does.
     */
    private static JsonElement upgrade(JsonObject req) {
        CompoundTag tag = J.nbt(req.get("structure").getAsString());
        int from = req.get("data_version").getAsInt();
        int to = SharedConstants.getCurrentVersion().dataVersion().version();
        nameBlockEntities(tag);
        CompoundTag out = DataFixTypes.STRUCTURE.update(DataFixers.getDataFixer(), tag, from, to);
        JsonObject o = new JsonObject();
        o.addProperty("structure", J.b64(out));
        o.addProperty("data_version", to);
        return o;
    }

    /**
     * Litematica leaves the type out of block entity tags, and the data fixers find a block entity's
     * fixes by its type: without it, old item counts and names stay unreadable. Fills it in from the
     * block, where that block still has the same name.
     */
    private static void nameBlockEntities(CompoundTag structure) {
        ListTag palette = structure.getListOrEmpty("palette");
        for (int i = 0; i < structure.getListOrEmpty("blocks").size(); i++) {
            CompoundTag block = structure.getListOrEmpty("blocks").getCompoundOrEmpty(i);
            CompoundTag nbt = block.getCompound("nbt").orElse(null);
            if (nbt == null || nbt.contains("id")) {
                continue;
            }
            CompoundTag entry = palette.getCompoundOrEmpty(block.getIntOr("state", 0));
            String name = entry.getStringOr("Name", entry.getStringOr("id", ""));
            Identifier id = Identifier.tryParse(name);
            if (id == null) {
                continue;
            }
            BuiltInRegistries.BLOCK.getOptional(id).ifPresent(b -> {
                if (b instanceof EntityBlock eb) {
                    BlockEntity be = eb.newBlockEntity(BlockPos.ZERO, b.defaultBlockState());
                    if (be != null) {
                        nbt.putString("id", BuiltInRegistries.BLOCK_ENTITY_TYPE.getKey(be.getType()).toString());
                    }
                }
            });
        }
    }

    private static JsonElement set(JsonObject req) {
        ServerLevel level = Rdk.level();
        int flags = J.bool(req, "update", true) ? Block.UPDATE_ALL : SILENT;
        Map<String, BlockState> parsed = new HashMap<>();
        int changed = 0;
        for (JsonElement e : req.getAsJsonArray("blocks")) {
            JsonArray b = e.getAsJsonArray();
            BlockPos p = new BlockPos(b.get(0).getAsInt(), b.get(1).getAsInt(), b.get(2).getAsInt());
            BlockState s = parsed.computeIfAbsent(b.get(3).getAsString(), J::state);
            Chunks.ensure(level, p);
            if (level.setBlock(p, s, flags)) {
                changed++;
                if (flags == SILENT) {
                    Chunks.pasted(level, p);
                }
            }
            if (b.size() > 4) {
                loadBlockEntity(level, p, J.nbt(b.get(4).getAsString()));
            }
        }
        JsonObject o = new JsonObject();
        o.addProperty("changed", changed);
        return o;
    }

    static void loadBlockEntity(ServerLevel level, BlockPos p, CompoundTag tag) {
        BlockEntity be = level.getBlockEntity(p);
        if (be == null) {
            return;
        }
        try (ProblemReporter.ScopedCollector r = new ProblemReporter.ScopedCollector(Rdk.LOG)) {
            be.loadWithComponents(TagValueInput.create(r, level.registryAccess(), tag));
        }
        be.setChanged();
        level.sendBlockUpdated(p, be.getBlockState(), be.getBlockState(), Block.UPDATE_ALL);
    }

    static CompoundTag saveBlockEntity(ServerLevel level, BlockEntity be) {
        return be.saveWithFullMetadata(level.registryAccess());
    }

    private static JsonElement get(JsonObject req) {
        ServerLevel level = Rdk.level();
        BoundingBox box = J.area(req.get("area"));
        Map<BlockState, Integer> ids = new HashMap<>();
        JsonArray palette = new JsonArray();
        JsonArray data = new JsonArray();
        JsonArray bes = new JsonArray();
        boolean withEntities = J.bool(req, "block_entities", true);
        BlockPos.MutableBlockPos p = new BlockPos.MutableBlockPos();
        for (int y = box.minY(); y <= box.maxY(); y++) {
            for (int z = box.minZ(); z <= box.maxZ(); z++) {
                for (int x = box.minX(); x <= box.maxX(); x++) {
                    p.set(x, y, z);
                    BlockGetter blocks = Chunks.look(level, p);
                    BlockState s = blocks == null ? Blocks.VOID_AIR.defaultBlockState() : blocks.getBlockState(p);
                    Integer id = ids.get(s);
                    if (id == null) {
                        id = ids.size();
                        ids.put(s, id);
                        palette.add(J.name(s));
                    }
                    data.add(id);
                    if (withEntities && s.hasBlockEntity()) {
                        BlockEntity be = blocks.getBlockEntity(p);
                        if (be != null) {
                            JsonArray b = J.arr(p.immutable());
                            b.add(J.b64(saveBlockEntity(level, be)));
                            bes.add(b);
                        }
                    }
                }
            }
        }
        JsonObject o = new JsonObject();
        o.add("palette", palette);
        o.add("data", data);
        o.add("block_entities", bes);
        return o;
    }

    private static JsonElement clear(JsonObject req) {
        ServerLevel level = Rdk.level();
        BoundingBox box = J.area(req.get("area"));
        int removed = 0;
        for (Entity e : level.getEntities((Entity) null, J.aabb(box), e -> !(e instanceof Player))) {
            e.discard();
            removed++;
        }
        BlockState air = Blocks.AIR.defaultBlockState();
        for (BlockPos p : BlockPos.betweenClosed(box.minX(), box.minY(), box.minZ(), box.maxX(), box.maxY(), box.maxZ())) {
            Chunks.ensure(level, p);
            if (level.setBlock(p, air, SILENT)) {
                Chunks.pasted(level, p);
            }
        }
        level.getBlockTicks().clearArea(box);
        level.getFluidTicks().clearArea(box);
        level.clearBlockEvents(box);
        JsonObject o = new JsonObject();
        o.addProperty("entities", removed);
        return o;
    }

    private static void tick(JsonObject req, CompletableFuture<JsonElement> done) {
        int n = J.integer(req, "n", 1);
        BooleanSupplier until = req.has("until") ? Conditions.compile(req.get("until")) : null;
        Rdk.runTicks(n, until, req.has("sample") ? new Sample(req.getAsJsonObject("sample")) : null, done);
    }

    static JsonObject describe(Entity e, boolean withNbt) {
        JsonObject o = new JsonObject();
        o.addProperty("id", EntityType.getKey(e.getType()).toString());
        o.addProperty("uuid", e.getUUID().toString());
        o.addProperty("eid", e.getId());
        o.add("pos", J.arr(e.position()));
        Vec3 v = e.getDeltaMovement();
        if (v.lengthSqr() > 0) {
            o.add("motion", J.arr(v));
        }
        if (e.hasCustomName()) {
            o.addProperty("name", e.getCustomName().getString());
        }
        if (e.getVehicle() != null) {
            o.addProperty("vehicle", e.getVehicle().getUUID().toString());
        }
        if (withNbt) {
            o.addProperty("in_wall", e.isInWall());
            o.addProperty("nbt", J.b64(save(e)));
        }
        return o;
    }

    static CompoundTag save(Entity e) {
        try (ProblemReporter.ScopedCollector r = new ProblemReporter.ScopedCollector(Rdk.LOG)) {
            TagValueOutput out = TagValueOutput.createWithContext(r, e.registryAccess());
            e.saveWithoutId(out);
            CompoundTag tag = out.buildResult();
            tag.putString("id", EntityType.getKey(e.getType()).toString());
            return tag;
        }
    }

    private static JsonElement entities(JsonObject req) {
        ServerLevel level = Rdk.level();
        boolean nbt = J.bool(req, "nbt", false);
        JsonArray out = new JsonArray();
        for (Entity e : level.getEntities((Entity) null, J.aabb(J.area(req.get("area"))), e -> !(e instanceof Player))) {
            out.add(describe(e, nbt));
        }
        return out;
    }

    static Entity spawn(ServerLevel level, CompoundTag tag, Vec3 pos) {
        if (pos != null) {
            Chunks.ensure(level, BlockPos.containing(pos));
        }
        Entity entity = EntityType.loadEntityRecursive(tag, level, new EntitySpawnRequest(EntitySpawnReason.COMMAND, false), e -> {
            if (pos != null) {
                e.snapTo(pos.x, pos.y, pos.z, e.getYRot(), e.getXRot());
            }
            return e;
        });
        if (entity == null) {
            throw new IllegalArgumentException("cannot make entity " + tag.getStringOr("id", "?"));
        }
        if (!level.tryAddFreshEntityWithPassengers(entity)) {
            throw new IllegalStateException("an entity with uuid " + entity.getUUID() + " already exists");
        }
        return entity;
    }

    private static JsonElement summon(JsonObject req) {
        CompoundTag tag = J.nbtOf(req);
        // "id" is the request's own number, so the entity type comes as "entity".
        String id = req.get("entity").getAsString();
        tag.putString("id", id.contains(":") ? id : "minecraft:" + id);
        Entity e = spawn(Rdk.level(), tag, J.vec(req.get("pos")));
        return describe(e, false);
    }

    static Entity entity(JsonObject req) {
        Entity e = Rdk.level().getEntity(UUID.fromString(req.get("uuid").getAsString()));
        if (e == null) {
            throw new IllegalArgumentException("no entity " + req.get("uuid").getAsString());
        }
        return e;
    }

    private static JsonElement edit(JsonObject req) {
        Entity e = entity(req);
        CompoundTag tag = save(e);
        tag.merge(J.nbtOf(req));
        try (ProblemReporter.ScopedCollector r = new ProblemReporter.ScopedCollector(Rdk.LOG)) {
            e.load(TagValueInput.create(r, e.registryAccess(), tag));
        }
        return describe(e, false);
    }

    /** Tells that a block entity changed, as closing a click on a slot of its menu does (`Slot.setChanged`). */
    private static JsonElement changed(JsonObject req) {
        BlockPos p = J.pos(req.get("pos"));
        BlockEntity be = Rdk.level().getBlockEntity(p);
        if (be == null) {
            throw new IllegalArgumentException("no block entity at " + p);
        }
        be.setChanged();
        return new JsonObject();
    }

    /** What decides an entity's movement this tick: the blocks it stands on and is slowed by. */
    private static JsonElement probe(JsonObject req) {
        Entity e = entity(req);
        JsonObject o = new JsonObject();
        o.add("block", J.arr(e.blockPosition()));
        o.add("affecting", J.arr(e.getBlockPosBelowThatAffectsMyMovement()));
        o.addProperty("on_ground", e.onGround());
        try {
            java.lang.reflect.Method m = Entity.class.getDeclaredMethod("getBlockSpeedFactor");
            m.setAccessible(true);
            o.addProperty("speed_factor", (float) m.invoke(e));
            java.lang.reflect.Field f = Entity.class.getDeclaredField("mainSupportingBlockPos");
            f.setAccessible(true);
            o.addProperty("support", String.valueOf(f.get(e)));
        } catch (ReflectiveOperationException ex) {
            o.addProperty("error", ex.toString());
        }
        return o;
    }

    /** Removes one entity, or every one but players in an area, with nothing dropped. */
    private static JsonElement remove(JsonObject req) {
        if (req.has("area")) {
            Rdk.level().getEntities((Entity) null, J.aabb(J.area(req.get("area"))), e -> !(e instanceof Player)).forEach(Entity::discard);
        } else {
            entity(req).discard();
        }
        return new JsonObject();
    }

    private static JsonElement command(JsonObject req) {
        List<String> lines = new ArrayList<>();
        CommandSource capture = new CommandSource() {
            @Override
            public void sendSystemMessage(Component message) {
                lines.add(message.getString());
            }

            @Override
            public boolean acceptsSuccess() {
                return true;
            }

            @Override
            public boolean acceptsFailure() {
                return true;
            }

            @Override
            public boolean shouldInformAdmins() {
                return false;
            }
        };
        CommandSourceStack source = Rdk.server.createCommandSourceStack().withLevel(Rdk.level()).withSource(capture);
        String cmd = req.get("cmd").getAsString();
        Rdk.server.getCommands().performPrefixedCommand(source, cmd.startsWith("/") ? cmd.substring(1) : cmd);
        JsonArray out = new JsonArray();
        lines.forEach(out::add);
        return out;
    }

    /** Chooses the dimension every later request works in. */
    private static JsonElement dimension(JsonObject req) {
        Identifier id = Identifier.parse(req.get("dimension").getAsString());
        ServerLevel level = Rdk.server.getLevel(ResourceKey.create(Registries.DIMENSION, id));
        if (level == null) {
            throw new IllegalArgumentException("no dimension " + id);
        }
        Rdk.enter(level);
        return new JsonObject();
    }

    /** Adds the function `name` with the given `lines`, as a data pack would hold it. */
    private static JsonElement function(JsonObject req) {
        Identifier id = Identifier.parse(req.get("name").getAsString());
        List<String> lines = new ArrayList<>();
        req.getAsJsonArray("lines").forEach(l -> lines.add(l.getAsString()));
        ServerFunctionManager manager = Rdk.server.getFunctions();
        try {
            Field held = ServerFunctionManager.class.getDeclaredField("library");
            held.setAccessible(true);
            ServerFunctionLibrary library = (ServerFunctionLibrary) held.get(manager);
            Field parsers = ServerFunctionLibrary.class.getDeclaredField("parserProvider");
            parsers.setAccessible(true);
            @SuppressWarnings("unchecked")
            var parser = (CommandParser.Provider<CommandSourceStack>) parsers.get(library);
            CommandFunction<CommandSourceStack> function = CommandFunction.fromLines(id, parser, lines);
            Map<Identifier, CommandFunction<CommandSourceStack>> functions = new HashMap<>(library.getFunctions());
            functions.put(id, function);
            Field all = ServerFunctionLibrary.class.getDeclaredField("functions");
            all.setAccessible(true);
            all.set(library, Map.copyOf(functions));
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
        return new JsonObject();
    }

    /**
     * With `omen`, starts a raid at `pos` as a player's raid omen of that level does. Tells how the
     * raid there stands, or null where there is none.
     */
    private static JsonElement raid(JsonObject req) {
        ServerLevel level = Rdk.level();
        BlockPos pos = J.pos(req.get("pos"));
        if (req.has("omen")) {
            ServerPlayer p = Actor.player();
            p.addEffect(new MobEffectInstance(MobEffects.RAID_OMEN, 600, req.get("omen").getAsInt() - 1));
            level.getRaids().createOrExtendRaid(p, pos);
            p.removeEffect(MobEffects.RAID_OMEN);
        }
        Raid raid = level.getRaidAt(pos);
        if (raid == null) {
            return JsonNull.INSTANCE;
        }
        JsonObject o = new JsonObject();
        o.addProperty("wave", raid.getGroupsSpawned());
        o.addProperty("alive", raid.getTotalRaidersAlive());
        o.addProperty("victory", raid.isVictory());
        o.addProperty("loss", raid.isLoss());
        return o;
    }

    /** Marks an area as one piece of a generated structure, which natural spawning asks for; no block changes. */
    private static JsonElement structure(JsonObject req) {
        ServerLevel level = Rdk.level();
        BoundingBox box = J.area(req.get("area"));
        Structure structure = level.registryAccess().lookupOrThrow(Registries.STRUCTURE).getValue(Identifier.parse(req.get("structure").getAsString()));
        if (structure == null) {
            throw new IllegalArgumentException("no structure " + req.get("structure"));
        }
        ChunkPos first = new ChunkPos(box.minX() >> 4, box.minZ() >> 4);
        PiecesContainer pieces = new PiecesContainer(List.of(new NetherFortressPieces.BridgeCrossing(0, box, Direction.NORTH)));
        level.getChunk(first.x(), first.z()).setStartForStructure(structure, new StructureStart(structure, first, 0, pieces));
        for (int x = box.minX() >> 4; x <= box.maxX() >> 4; x++) {
            for (int z = box.minZ() >> 4; z <= box.maxZ() >> 4; z++) {
                level.getChunk(x, z).addReferenceForStructure(structure, ChunkPos.pack(first.x(), first.z()));
            }
        }
        return new JsonObject();
    }

    /** Descriptions of the entities in an area, taken every so many ticks of a run. */
    static final class Sample {
        private final ServerLevel level = Rdk.level();
        private final AABB area;
        private final int every;
        private final boolean nbt;
        final JsonArray taken = new JsonArray();

        Sample(JsonObject o) {
            area = J.aabb(J.area(o.get("area")));
            every = Math.max(1, J.integer(o, "every", 1));
            nbt = J.bool(o, "nbt", false);
        }

        void take(int ran) {
            if (ran % every == 0) {
                JsonArray now = new JsonArray();
                level.getEntities((Entity) null, area, e -> !(e instanceof Player)).forEach(e -> now.add(describe(e, nbt)));
                taken.add(now);
            }
        }
    }

    private static JsonElement stop() {
        Rdk.server.execute(() -> Rdk.server.halt(false));
        return new JsonPrimitive(true);
    }
}

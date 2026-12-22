package rdk;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonPrimitive;
import java.util.ArrayList;
import java.util.BitSet;
import java.util.HashMap;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.core.BlockPos;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.level.BlockEventData;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.levelgen.structure.BoundingBox;
import net.minecraft.world.ticks.LevelTicks;
import net.minecraft.world.ticks.ScheduledTick;

/**
 * Links every block change to what led to it, as the simulator's `causes.rs` does: the same steps,
 * joined the same way, so the two records can be laid side by side.
 *
 * Off until asked for, and then only for a number of game ticks and of steps. While off, each hook
 * costs one test of {@link #on}. Steps outside the watched areas are kept too, as a chain may pass
 * through them, but only those that lead to something inside are sent.
 */
public final class Causes {
    /** Whether steps are being recorded; every hook tests this first. */
    public static boolean on;

    private static final int DEFAULT_LIMIT = 200_000;
    private static final int MOST = 2_000_000;

    private static final String ACTION = "action";
    private static final String GAME = "game";
    private static final String DIRECT = "direct";
    private static final String NEIGHBOR = "neighbor";
    private static final String SHAPE = "shape";

    /** What a step is: how {@code a}, {@code b}, {@code n} and {@code m} of a {@link Node} read. */
    private enum Kind { CHANGE, TICK, FLUID_TICK, EVENT, BLOCK_ENTITY, ENTITY, RANDOM_TICK, WEATHER, PLAYER, COMMAND, WORK }

    private static final class Node {
        int parent;
        String via;
        String after;
        long tick;
        String phase;
        Kind kind;
        BlockPos pos;
        Object a;
        Object b;
        int n;
        int m;
    }

    /**
     * The step that work belongs to, or -1, and how the work was reached from it. Without a step
     * it tells why there is none.
     */
    private record Link(int parent, String via) {
        /** Done from outside. */
        static final Link NONE = new Link(-1, ACTION);
        /** Done by the game's tick, in no step that is told. */
        static final Link TICK = new Link(-1, GAME);
        /** There before the recording began, or read from what was saved. */
        static final Link UNKNOWN = new Link(-1, DIRECT);

        static Link outside() {
            return ACTION.equals(Rdk.phase) ? NONE : TICK;
        }
    }

    /** A block change a step made itself: its place and its step. */
    private record Made(BlockPos pos, int step) {}

    /** Where an update comes from, as far as it tells: around a place, from one, or to one. */
    private enum From { AROUND, AT, TO }

    /** How many of a step's latest changes are looked through for the one that sends an update. */
    private static final int LOOKED_AT = 512;

    /** What the game is in the middle of. A step in {@code pending} is added once something comes of it. */
    private static final class Frame {
        Object tag;
        Link link;
        Node pending;
        /** Belongs to whatever the frame below does. */
        boolean same;
        /** Where in {@link #MADE} the changes begin that it makes itself. */
        int from;
        /** The block that tells its neighbours something in it. */
        BlockPos speaker;
    }

    private record Change(long tick, String phase, BlockPos pos, BlockState from, BlockState to, int step) {}

    private static final List<BoundingBox> AREAS = new ArrayList<>();
    private static final List<Node> NODES = new ArrayList<>();
    private static final List<Change> CHANGES = new ArrayList<>();
    private static final List<Frame> FRAMES = new ArrayList<>();
    private static int depth;
    /**
     * The changes the steps being worked on made themselves. A block often changes first and tells
     * its neighbours after, when that change is over; its updates are linked to it through this.
     */
    private static final List<Made> MADE = new ArrayList<>();
    /** One past the last one found, as a long list is told in the order it was made. */
    private static int next;
    /** The block that sent the shape update being queued. */
    private static BlockPos shapeFrom;

    /** What queued work was queued by, until it runs. */
    private static final Map<Object, Link> UPDATES = new IdentityHashMap<>();
    private static final Map<ScheduledTick<?>, Link> TICKS = new IdentityHashMap<>();
    private static final Map<BlockEventData, Link> EVENTS = new HashMap<>();
    private static final Map<BlockEntity, Link> BLOCK_ENTITIES = new IdentityHashMap<>();
    private static final Map<Entity, Link> ENTITIES = new IdentityHashMap<>();
    /** What the tick or event about to run was queued by. */
    private static Link due = Link.UNKNOWN;

    private static ServerLevel level;
    private static Thread thread;
    private static long from;
    private static long ticks;
    private static int limit;
    private static String ended;
    private static long endedAt;
    /** Whether the next write to a chunk section is `Level.setBlock`'s own. */
    private static boolean writing;
    private static int unseen;

    private Causes() {}

    /** Starts recording what happens in `areas` for `ticks` game ticks, keeping at most `limit` steps. */
    static JsonElement start(JsonObject req) {
        int n = req.get("ticks").getAsInt();
        if (n < 0) {
            throw new IllegalArgumentException("ticks must not be negative");
        }
        List<BoundingBox> areas = new ArrayList<>();
        for (JsonElement a : req.getAsJsonArray("areas")) {
            areas.add(J.area(a));
        }
        if (areas.isEmpty()) {
            throw new IllegalArgumentException("no area to record");
        }
        CausesPlugin.loadTargets();
        forget();
        AREAS.addAll(areas);
        level = Rdk.level();
        thread = Thread.currentThread();
        from = Rdk.ticks;
        ticks = n;
        limit = Math.clamp(J.integer(req, "limit", DEFAULT_LIMIT), 1, MOST);
        on = true;
        return new JsonObject();
    }

    private static void forget() {
        on = false;
        AREAS.clear();
        NODES.clear();
        CHANGES.clear();
        unseen = 0;
        ended = null;
        release();
    }

    private static void release() {
        FRAMES.clear();
        idle();
        UPDATES.clear();
        TICKS.clear();
        EVENTS.clear();
        BLOCK_ENTITIES.clear();
        ENTITIES.clear();
        due = Link.UNKNOWN;
        shapeFrom = null;
        writing = false;
    }

    private static void stop(String why) {
        if (on) {
            on = false;
            ended = why;
            endedAt = now();
            release();
        }
    }

    private static long now() {
        return ACTION.equals(Rdk.phase) ? Rdk.ticks : Rdk.ticks + 1;
    }

    private static boolean here(Level l) {
        return l == level && Thread.currentThread() == thread;
    }

    /** Ends the recording and returns it. */
    static JsonElement take() {
        if (AREAS.isEmpty()) {
            throw new IllegalStateException("causes are not being recorded");
        }
        stop("taken");
        BitSet keep = new BitSet(NODES.size());
        for (Change c : CHANGES) {
            if (c.step >= 0) {
                keep.set(c.step);
            }
        }
        for (int i = NODES.size() - 1; i >= 0; i--) {
            Node n = NODES.get(i);
            // A tick or event that came to nothing still tells where two runs part.
            if ((n.kind == Kind.TICK || n.kind == Kind.FLUID_TICK || n.kind == Kind.EVENT) && inside(n.pos)) {
                keep.set(i);
            }
            // A step is always added after its parent.
            if (keep.get(i) && n.parent >= 0) {
                keep.set(n.parent);
            }
        }
        Names names = new Names();
        int[] at = new int[NODES.size()];
        JsonArray nodes = new JsonArray();
        for (int i = keep.nextSetBit(0); i >= 0; i = keep.nextSetBit(i + 1)) {
            at[i] = nodes.size();
            Node n = NODES.get(i);
            JsonArray o = new JsonArray();
            o.add(n.parent < 0 ? -1 : at[n.parent]);
            o.add(names.of(n.via));
            o.add(names.of(n.after));
            o.add(n.tick);
            o.add(names.of(n.phase));
            o.add(names.of(n.kind.name().toLowerCase(java.util.Locale.ROOT)));
            add(o, n.pos);
            o.add(names.of(n.a));
            o.add(names.of(n.b));
            o.add(n.n);
            o.add(n.m);
            nodes.add(o);
        }
        JsonArray changes = new JsonArray();
        for (Change c : CHANGES) {
            JsonArray o = new JsonArray();
            o.add(c.tick);
            o.add(names.of(c.phase));
            add(o, c.pos);
            o.add(names.of(c.from));
            o.add(names.of(c.to));
            o.add(c.step < 0 ? -1 : at[c.step]);
            changes.add(o);
        }
        JsonObject r = new JsonObject();
        r.addProperty("from", from);
        r.addProperty("ended", ended);
        r.addProperty("ended_at", endedAt);
        r.add("names", names.list);
        r.add("nodes", nodes);
        r.add("changes", changes);
        r.add("gaps", gaps());
        forget();
        return r;
    }

    /** What the record cannot hold in this game, so that a hole in it is not read as a cause. */
    private static JsonArray gaps() {
        JsonArray out = new JsonArray();
        CausesPlugin.missing().forEach(out::add);
        if (unseen > 0) {
            out.add(unseen + " blocks were written straight into chunk sections, past Level.setBlock: "
                + "those changes are not in the record");
        }
        if (FabricLoader.getInstance().isModLoaded("moonrise")) {
            out.add("Moonrise runs chunk loading between ticks of blocks and entities: "
                + "what a chunk changes as it loads has no cause");
        }
        return out;
    }

    private static void add(JsonArray o, BlockPos p) {
        o.add(p.getX());
        o.add(p.getY());
        o.add(p.getZ());
    }

    /** Every name once, in the order first used; steps hold its place in the list. */
    private static final class Names {
        final JsonArray list = new JsonArray();
        private final Map<Object, Integer> ids = new HashMap<>();

        int of(Object o) {
            if (o == null) {
                return -1;
            }
            Integer id = ids.get(o);
            if (id == null) {
                id = list.size();
                ids.put(o, id);
                list.add(new JsonPrimitive(o instanceof BlockState s ? J.name(s)
                    : o instanceof Block b ? BuiltInRegistries.BLOCK.getKey(b).toString() : o.toString()));
            }
            return id;
        }
    }

    private static boolean inside(BlockPos pos) {
        for (BoundingBox b : AREAS) {
            if (b.isInside(pos)) {
                return true;
            }
        }
        return false;
    }

    private static Node node(Link cause, String via, Kind kind, BlockPos pos, Object a, Object b, int n, int m) {
        Node o = new Node();
        o.parent = cause.parent;
        o.via = via == null ? cause.via : via;
        o.after = via != null && (cause.parent < 0 || cause.via != DIRECT) ? cause.via : null;
        o.tick = now();
        o.phase = Rdk.phase;
        o.kind = kind;
        o.pos = pos.immutable();
        o.a = a;
        o.b = b;
        o.n = n;
        o.m = m;
        return o;
    }

    private static int add(Node n) {
        if (NODES.size() >= limit) {
            stop("limit");
            return -1;
        }
        NODES.add(n);
        return NODES.size() - 1;
    }

    private static Frame push(Object tag) {
        if (depth == FRAMES.size()) {
            FRAMES.add(new Frame());
        }
        Frame f = FRAMES.get(depth++);
        f.tag = tag;
        f.link = Link.NONE;
        f.pending = null;
        f.same = false;
        f.from = MADE.size();
        f.speaker = null;
        return f;
    }

    /** Nothing is being worked on. */
    private static void idle() {
        depth = 0;
        next = 0;
        MADE.clear();
    }

    /** Leaves the innermost frame of this kind, and any inside it that something left open. */
    private static void pop(Object tag) {
        for (int i = depth - 1; i >= 0; i--) {
            if (FRAMES.get(i).tag == tag) {
                for (int j = depth - 1; j >= i; j--) {
                    Frame f = FRAMES.get(j);
                    if (!f.same && MADE.size() > f.from) {
                        MADE.subList(f.from, MADE.size()).clear();
                    }
                }
                depth = i;
                return;
            }
        }
    }

    private static boolean beside(BlockPos a, BlockPos b) {
        return a.distManhattan(b) == 1;
    }

    /**
     * What an update goes back to: the change of the block that sends it, when the current step
     * made that change, and the current step otherwise. With several changes that may be the
     * sender's it is the step that made them, so that no wrong block is named.
     */
    private static Link sender(From how, BlockPos pos) {
        int from = 0;
        BlockPos speaker = null;
        for (int i = depth - 1; i >= 0; i--) {
            Frame f = FRAMES.get(i);
            if (!f.same) {
                from = f.from;
                break;
            }
            if (speaker == null) {
                speaker = f.speaker;
            }
        }
        int n = MADE.size();
        if (n > from) {
            int found = made(speaker != null ? speaker : pos, from);
            if (found < 0 && speaker == null && how != From.AT) {
                for (int i = n - 1; i >= Math.max(from, n - LOOKED_AT); i--) {
                    if (beside(MADE.get(i).pos, pos)) {
                        if (found < 0) {
                            found = i;
                        } else if (!MADE.get(i).pos.equals(MADE.get(found).pos)) {
                            found = -1;
                            break;
                        }
                    }
                }
            }
            if (found >= 0) {
                next = found + 1;
                return new Link(MADE.get(found).step, DIRECT);
            }
        }
        return current();
    }

    /** The latest change at `pos` among those from `from` on, or -1. */
    private static int made(BlockPos pos, int from) {
        int n = MADE.size();
        for (int i = n - 1; i >= Math.max(from, n - LOOKED_AT); i--) {
            if (MADE.get(i).pos.equals(pos)) {
                return i;
            }
        }
        return next >= from && next < n && MADE.get(next).pos.equals(pos) ? next : -1;
    }

    /** The step that what happens now belongs to. */
    private static Link current() {
        int i = depth - 1;
        while (i >= 0 && FRAMES.get(i).same) {
            i--;
        }
        if (i < 0) {
            return Link.outside();
        }
        Frame f = FRAMES.get(i);
        if (f.pending != null) {
            int id = add(f.pending);
            if (id < 0) {
                return Link.outside();
            }
            f.pending = null;
            f.link = new Link(id, DIRECT);
        }
        return f.link;
    }

    /** Begins work nothing else is in the middle of. */
    private static Frame root(Object tag) {
        idle();
        return push(tag);
    }

    /** Remembers what queued `work`, unless so much is waiting that the record has to end. */
    private static <K> void queue(Map<K, Link> waiting, K work) {
        queue(waiting, work, current());
    }

    private static <K> void queue(Map<K, Link> waiting, K work, Link c) {
        // An update nothing recorded led to: what waits has to keep when that was.
        if (c.parent < 0 && (c.via == NEIGHBOR || c.via == SHAPE)) {
            c = Link.outside();
        }
        if (waiting.size() >= limit) {
            stop("limit");
        }
        if (on) {
            waiting.put(work, c);
        }
    }

    /** Called as a dimension's tick begins: ends a recording that has run its ticks. */
    public static void levelTick(ServerLevel l) {
        if (!here(l)) {
            return;
        }
        idle();
        if (l.tickRateManager().runsNormally() && Rdk.ticks - from >= ticks) {
            stop("ticks");
        }
    }

    /** Called between ticks, before a request: whatever a failed one left open is over. */
    static void request() {
        idle();
    }

    /** `Level.setBlock` begins. */
    public static void setBlock(Level l, BlockPos pos, BlockState to) {
        if (Thread.currentThread() != thread) {
            return;
        }
        writing = true;
        if (l != level) {
            return;
        }
        BlockState before = l.isInValidBounds(pos) ? l.getBlockState(pos) : to;
        if (before == to) {
            push(Kind.CHANGE).same = true;
            return;
        }
        int id = add(node(current(), null, Kind.CHANGE, pos, before, to, 0, 0));
        if (on) {
            push(Kind.CHANGE).link = new Link(id, DIRECT);
        }
    }

    /** `Level.setBlock` returns. */
    public static void blockSet(Level l) {
        if (Thread.currentThread() == thread) {
            writing = false;
            if (l == level) {
                int i = depth - 1;
                while (i >= 0 && FRAMES.get(i).tag != Kind.CHANGE) {
                    i--;
                }
                int id = i < 0 || FRAMES.get(i).same ? -1 : FRAMES.get(i).link.parent;
                pop(Kind.CHANGE);
                if (id >= 0) {
                    MADE.add(new Made(NODES.get(id).pos, id));
                }
            }
        }
    }

    /** A block changed, as {@link Trace} records it: once what it set off has run. */
    public static void changed(ServerLevel l, BlockPos pos, BlockState was, BlockState is) {
        if (!here(l) || !inside(pos)) {
            return;
        }
        Link c = current();
        int id = c.parent;
        Node n = id < 0 ? null : NODES.get(id);
        if (n == null || c.via != DIRECT || n.kind != Kind.CHANGE || !n.pos.equals(pos)) {
            id = add(node(c, null, Kind.CHANGE, pos, was, is, 0, 0));
            if (on) {
                MADE.add(new Made(pos.immutable(), id));
            }
        }
        if (on) {
            CHANGES.add(new Change(now(), Rdk.phase, pos.immutable(), was, is, id));
        }
    }

    /** A chunk section is written to. */
    public static void sectionWritten() {
        if (Thread.currentThread() == thread) {
            if (!writing) {
                unseen++;
            }
            writing = false;
        }
    }

    /** A block written past `Level.setBlock` by something {@link #changed} is told about. */
    public static void writtenDirectly(ServerLevel l, BlockPos pos, BlockState was, BlockState is) {
        if (Thread.currentThread() == thread) {
            unseen--;
            changed(l, pos, was, is);
        }
    }

    /** `CollectingNeighborUpdater.addAndRun`: an update is queued. */
    public static void updateQueued(Level l, BlockPos pos, Object update) {
        if (here(l)) {
            Link c = switch (update.getClass().getSimpleName()) {
                case "ShapeUpdate" -> shapeFrom == null ? current() : sender(From.AT, shapeFrom);
                case "MultiNeighborUpdate" -> sender(From.AROUND, pos);
                default -> sender(From.TO, pos);
            };
            queue(UPDATES, update, c);
        }
    }

    /** `CollectingNeighborUpdater.shapeUpdate`: the update queued next is from the block at `from`. */
    public static void shapeSent(Level l, BlockPos from) {
        if (here(l)) {
            shapeFrom = from;
        }
    }

    /** The block at `pos` tells its neighbours something, which the places of its updates do not show. */
    public static void speaks(Object l, BlockPos pos) {
        if (l == level && Thread.currentThread() == thread) {
            Frame f = push(From.AT);
            f.same = true;
            f.speaker = pos.immutable();
        }
    }

    public static void spoke(Object l) {
        if (l == level && Thread.currentThread() == thread) {
            pop(From.AT);
        }
    }

    /** Alternate Current's wire at `pos` tells a neighbour at once, past the updater. */
    public static void wireTells(Level l, BlockPos pos, boolean shape) {
        if (here(l)) {
            Link c = sender(From.AT, pos);
            if (on) {
                push(From.TO).link = new Link(c.parent, shape ? SHAPE : NEIGHBOR);
            }
        }
    }

    public static void wireTold(Level l) {
        if (here(l)) {
            pop(From.TO);
        }
    }

    /** A part of the tick that belongs to no block or entity. */
    public static void work(ServerLevel l, BlockPos pos, String name) {
        if (here(l)) {
            root(Kind.WORK).pending = node(Link.UNKNOWN, "work", Kind.WORK, pos, name, null, 0, 0);
        }
    }

    public static void worked(ServerLevel l) {
        if (here(l)) {
            pop(Kind.WORK);
        }
    }

    /** An update, or one side of an update to all sides, is about to run. */
    public static void update(Level l, Object update) {
        if (here(l)) {
            Link c = UPDATES.getOrDefault(update, Link.UNKNOWN);
            push(UPDATES).link = new Link(c.parent, update.getClass().getSimpleName().equals("ShapeUpdate") ? SHAPE : NEIGHBOR);
        }
    }

    public static void updated(Level l) {
        if (here(l)) {
            pop(UPDATES);
        }
    }

    /** The updater has nothing left to run. */
    public static void updatesDone(Level l) {
        if (here(l)) {
            UPDATES.clear();
        }
    }

    private static boolean ours(LevelTicks<?> t) {
        return Thread.currentThread() == thread && (t == level.getBlockTicks() || t == level.getFluidTicks());
    }

    /** `LevelTicks.schedule`. A tick already scheduled there keeps the cause it has. */
    public static <T> void scheduled(LevelTicks<T> t, ScheduledTick<T> tick) {
        if (ours(t) && !t.hasScheduledTick(tick.pos(), tick.type())) {
            queue(TICKS, tick);
        }
    }

    /** A scheduled tick is about to run. */
    public static void due(LevelTicks<?> t, ScheduledTick<?> tick) {
        if (ours(t)) {
            Link c = TICKS.remove(tick);
            due = c == null ? Link.UNKNOWN : c;
        }
    }

    public static void blockTick(ServerLevel l, BlockPos pos, Block block) {
        if (here(l)) {
            begin(Kind.TICK, "scheduled", pos, block, 0, 0);
        }
    }

    public static void fluidTick(ServerLevel l, BlockPos pos) {
        if (here(l)) {
            begin(Kind.FLUID_TICK, "scheduled", pos, null, 0, 0);
        }
    }

    private static void begin(Kind kind, String via, BlockPos pos, Block block, int a, int b) {
        int id = add(node(due, via, kind, pos, block, null, a, b));
        due = Link.UNKNOWN;
        if (on) {
            root(kind).link = new Link(id, DIRECT);
        }
    }

    public static void blockTicked(ServerLevel l) {
        if (here(l)) {
            pop(Kind.TICK);
        }
    }

    public static void fluidTicked(ServerLevel l) {
        if (here(l)) {
            pop(Kind.FLUID_TICK);
        }
    }

    /** `ServerLevel.blockEvent`: queued once per identical event, so the first cause stays. */
    public static void eventQueued(ServerLevel l, BlockPos pos, Block block, int a, int b) {
        if (here(l)) {
            BlockEventData e = new BlockEventData(pos.immutable(), block, a, b);
            if (!EVENTS.containsKey(e)) {
                queue(EVENTS, e);
            }
        }
    }

    /** A block event leaves the queue, whether or not its block is still there. */
    public static void eventDue(ServerLevel l, BlockEventData e) {
        if (here(l)) {
            Link c = EVENTS.remove(e);
            due = c == null ? Link.UNKNOWN : c;
        }
    }

    public static void event(ServerLevel l, BlockEventData e) {
        if (here(l)) {
            begin(Kind.EVENT, "queued", e.pos(), e.block(), e.paramA(), e.paramB());
        }
    }

    public static void eventRan(ServerLevel l) {
        if (here(l)) {
            pop(Kind.EVENT);
        }
    }

    public static void blockEntityMade(Level l, BlockEntity be) {
        if (here(l)) {
            queue(BLOCK_ENTITIES, be);
        }
    }

    public static void blockEntityTick(BlockEntity be) {
        if (here(be.getLevel())) {
            Link c = BLOCK_ENTITIES.getOrDefault(be, Link.UNKNOWN);
            root(Kind.BLOCK_ENTITY).pending = node(c, "block_entity", Kind.BLOCK_ENTITY, be.getBlockPos(), null, null, 0, 0);
        }
    }

    public static void blockEntityTicked(BlockEntity be) {
        // One that removed itself has still ticked.
        if (Thread.currentThread() == thread) {
            pop(Kind.BLOCK_ENTITY);
        }
    }

    public static void entityMade(ServerLevel l, Entity e) {
        if (here(l)) {
            queue(ENTITIES, e);
        }
    }

    /** An entity's tick and its riders', which belong to it as they do in the simulator. */
    public static void entityTick(ServerLevel l, Entity e) {
        if (here(l)) {
            Link c = ENTITIES.getOrDefault(e, Link.UNKNOWN);
            root(Kind.ENTITY).pending = node(c, "entity", Kind.ENTITY, e.blockPosition(), name(e), null, 0, 0);
        }
    }

    public static void entityTicked(ServerLevel l) {
        if (here(l)) {
            pop(Kind.ENTITY);
        }
    }

    private static String name(Entity e) {
        return BuiltInRegistries.ENTITY_TYPE.getKey(e.getType()).toString();
    }

    /** A chunk's random ticks and weather begin. */
    public static void chunkTick(ServerLevel l) {
        if (here(l)) {
            idle();
        }
    }

    /** A random tick. One another step asks for, such as a stem's on bone meal, belongs to that step. */
    public static void randomTick(ServerLevel l, BlockPos pos, BlockState state) {
        if (here(l)) {
            if (depth > 0) {
                push(Kind.RANDOM_TICK).same = true;
            } else {
                push(Kind.RANDOM_TICK).pending = node(Link.NONE, "random", Kind.RANDOM_TICK, pos, state.getBlock(), null, 0, 0);
            }
        }
    }

    public static void randomTicked(ServerLevel l) {
        if (here(l)) {
            pop(Kind.RANDOM_TICK);
        }
    }

    public static void weather(ServerLevel l, BlockPos pos) {
        if (here(l)) {
            root(Kind.WEATHER).pending = node(Link.NONE, "weather", Kind.WEATHER, pos, null, null, 0, 0);
        }
    }

    public static void weatherDone(ServerLevel l) {
        if (here(l)) {
            pop(Kind.WEATHER);
        }
    }

    /** A player does `what`, such as `breaks`, at `pos`. */
    public static void player(Level l, BlockPos pos, String what) {
        if (here(l)) {
            Link c = current();
            if (on) {
                push(Kind.PLAYER).pending = node(c, "player", Kind.PLAYER, pos, what, null, 0, 0);
            }
        }
    }

    public static void playerDone(Level l) {
        if (here(l)) {
            pop(Kind.PLAYER);
        }
    }

    /** A command or function runs. It may work in other dimensions than the one it is sent from. */
    public static void command(BlockPos pos, String what) {
        if (Thread.currentThread() == thread) {
            Link c = current();
            if (on) {
                push(Kind.COMMAND).pending = node(c, "command", Kind.COMMAND, pos, what, null, 0, 0);
            }
        }
    }

    public static void commandDone() {
        if (Thread.currentThread() == thread) {
            pop(Kind.COMMAND);
        }
    }
}

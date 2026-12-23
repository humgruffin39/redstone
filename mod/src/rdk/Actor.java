package rdk;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonPrimitive;
import com.mojang.authlib.GameProfile;
import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import java.util.concurrent.ConcurrentHashMap;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.protocol.game.ServerboundPlayerActionPacket;
import net.minecraft.resources.Identifier;
import net.minecraft.server.level.ClientInformation;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.server.level.ServerPlayer;
import net.minecraft.world.Container;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.InteractionResult;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.entity.ai.attributes.AttributeInstance;
import net.minecraft.world.item.BlockItem;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.context.BlockPlaceContext;
import net.minecraft.world.level.GameType;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.Vec3;

/** A survival player who clicks, places and mines exactly as a person would. */
final class Actor {
    private static final UUID ID = UUID.nameUUIDFromBytes("rdk-player".getBytes());
    private static RdkPlayer player;
    private static final UUID GUEST = UUID.nameUUIDFromBytes("rdk-guest".getBytes());
    private static RdkPlayer guest;
    private static final Map<Class<?>, Boolean> INTERACTIVE = new ConcurrentHashMap<>();
    private static final Method PLACEMENT_STATE;

    static {
        try {
            PLACEMENT_STATE = BlockItem.class.getDeclaredMethod("getPlacementState", BlockPlaceContext.class);
            PLACEMENT_STATE.setAccessible(true);
        } catch (NoSuchMethodException e) {
            throw new IllegalStateException(e);
        }
    }

    private Actor() {}

    static ServerPlayer player() {
        ServerLevel level = Rdk.level();
        if (player == null || player.level() != level) {
            player = new RdkPlayer(level, new GameProfile(ID, "rdk"));
            player.setGameMode(GameType.SURVIVAL);
        }
        return player;
    }

    /**
     * Puts a player into the level at `pos`, as mobs, spawners and raids look for one, in game mode
     * `mode`; without `pos` the one there leaves. It is not the player who clicks and places.
     */
    static JsonElement guest(JsonObject req) {
        if (guest != null) {
            guest.level().removePlayerImmediately(guest, Entity.RemovalReason.DISCARDED);
            guest = null;
        }
        JsonObject o = new JsonObject();
        if (req.has("pos")) {
            ServerLevel level = Rdk.level();
            Vec3 at = J.vec(req.get("pos"));
            Chunks.ensure(level, BlockPos.containing(at));
            Chunks.settle();
            guest = new RdkPlayer(level, new GameProfile(GUEST, "rdk-guest"));
            guest.setGameMode(GameType.byName(J.str(req, "mode", "survival")));
            guest.snapTo(at.x, at.y, at.z, 0, 0);
            level.addNewPlayer(guest);
            o.addProperty("uuid", guest.getUUID().toString());
            o.addProperty("players", level.players().size());
        }
        return o;
    }

    /**
     * What the player in the level does with what it holds: `click` a block face, `use` the item in the air,
     * `dig` a block or let it go (`undig`), or press `button` of the block's menu.
     */
    static JsonElement act(JsonObject req) {
        if (guest == null) {
            throw new IllegalArgumentException("no player is in the level");
        }
        ServerPlayer p = guest;
        ServerLevel level = p.level();
        BlockPos pos = req.has("pos") ? J.pos(req.get("pos")) : null;
        ItemStack held = p.getMainHandItem();
        boolean done = switch (req.get("act").getAsString()) {
            case "click" -> {
                Direction face = J.dir(req, "face", Direction.UP);
                BlockHitResult hit = new BlockHitResult(faceCenter(pos, face, 0.5), face, pos, false);
                yield mayInteract(level, pos)
                    && p.gameMode.useItemOn(p, level, held, InteractionHand.MAIN_HAND, hit).consumesAction();
            }
            case "use" -> p.gameMode.useItem(p, level, held, InteractionHand.MAIN_HAND).consumesAction();
            case "dig", "undig" -> {
                var action = req.get("act").getAsString().equals("dig")
                    ? ServerboundPlayerActionPacket.Action.START_DESTROY_BLOCK
                    : ServerboundPlayerActionPacket.Action.STOP_DESTROY_BLOCK;
                // It never moves, so nothing else tells it that it stands.
                p.setOnGround(true);
                p.gameMode.handleBlockBreakAction(pos, action, Direction.UP, level.getMaxY(), 0);
                yield level.getBlockState(pos).isAir();
            }
            case "button" -> {
                var menu = level.getBlockState(pos).getMenuProvider(level, pos).createMenu(1, p.getInventory(), p);
                // Carpet takes a button of a menu that is not open for its own.
                p.containerMenu = menu;
                boolean took = menu.clickMenuButton(p, J.integer(req, "button", 0));
                p.containerMenu = p.inventoryMenu;
                yield took;
            }
            default -> throw new IllegalArgumentException("unknown act " + req.get("act"));
        };
        return new JsonPrimitive(done);
    }

    /** Opens a container as a player's menu does, or closes it again: no menu is made. */
    static JsonElement open(JsonObject req) {
        BlockPos pos = J.pos(req.get("pos"));
        if (!(Rdk.level().getBlockEntity(pos) instanceof Container c)) {
            throw new IllegalArgumentException("no container at " + pos.toShortString());
        }
        if (J.bool(req, "open", true)) {
            c.startOpen(player());
        } else {
            c.stopOpen(player());
        }
        return new JsonObject();
    }

    static ItemStack item(String id) {
        if (id == null || id.equals("air") || id.isEmpty()) {
            return ItemStack.EMPTY;
        }
        Item item = BuiltInRegistries.ITEM.getValue(Identifier.parse(id.contains(":") ? id : "minecraft:" + id));
        return new ItemStack(item, item.getDefaultMaxStackSize());
    }

    /** Points the player at `hit` from `look`, far enough back that it never blocks the block it places. */
    private static void aim(ServerPlayer p, Vec3 hit, Direction look, float pitch) {
        float yaw = switch (look) {
            case SOUTH -> 0;
            case WEST -> 90;
            case NORTH -> 180;
            case EAST -> -90;
            default -> 0;
        };
        if (look == Direction.UP) {
            pitch = -89.9f;
        } else if (look == Direction.DOWN) {
            pitch = 89.9f;
        }
        Vec3 v = Vec3.directionFromRotation(pitch, yaw);
        Vec3 eye = hit.subtract(v.scale(3.5));
        p.snapTo(eye.x, eye.y - p.getEyeHeight(), eye.z, yaw, pitch);
        p.setYHeadRot(yaw);
    }

    private static Vec3 faceCenter(BlockPos pos, Direction face, double up) {
        Vec3 c = Vec3.atCenterOf(pos).add(face.getStepX() * 0.5, face.getStepY() * 0.5, face.getStepZ() * 0.5);
        return face.getAxis() == Direction.Axis.Y ? c : new Vec3(c.x, pos.getY() + up, c.z);
    }

    /** What `ServerGamePacketListenerImpl.handleUseItemOn` asks of the world border before a click. */
    private static boolean mayInteract(ServerLevel level, BlockPos pos) {
        return level.getWorldBorder().isWithinBounds(pos);
    }

    /** Right-clicks a block face. */
    static JsonElement use(JsonObject req) {
        ServerLevel level = Rdk.level();
        ServerPlayer p = player();
        BlockPos pos = J.pos(req.get("pos"));
        Direction face = J.dir(req, "face", Direction.UP);
        Vec3 hit = req.has("hit") ? J.vec(req.get("hit")) : faceCenter(pos, face, 0.5);
        ItemStack stack = item(J.str(req, "item", null));
        p.setItemInHand(InteractionHand.MAIN_HAND, stack);
        p.setShiftKeyDown(J.bool(req, "sneak", false));
        aim(p, hit, J.dir(req, "look", face.getOpposite()), 0);
        BlockState before = level.getBlockState(pos);
        InteractionResult r = mayInteract(level, pos)
            ? p.gameMode.useItemOn(p, level, stack, InteractionHand.MAIN_HAND, new BlockHitResult(hit, face, pos, false))
            : InteractionResult.FAIL;
        if (!r.consumesAction() && !stack.isEmpty()) {
            r = p.gameMode.useItem(p, level, stack, InteractionHand.MAIN_HAND);
        }
        p.setShiftKeyDown(false);
        JsonObject o = new JsonObject();
        o.addProperty("result", r.getClass().getSimpleName().toLowerCase());
        o.addProperty("before", J.name(before));
        o.addProperty("after", J.name(level.getBlockState(pos)));
        return o;
    }

    private record Way(BlockPos clicked, Direction face, Vec3 hit, Direction look, float pitch, boolean sneak, boolean supported) {}

    /**
     * Places a block the way a person would, choosing where to click and where to look so the block
     * comes out as asked, then right-clicks it until its other properties match.
     */
    static JsonElement place(JsonObject req) {
        ServerLevel level = Rdk.level();
        ServerPlayer p = player();
        BlockPos pos = J.pos(req.get("pos"));
        J.Pattern want = J.Pattern.parse(req.get("state").getAsString());
        Block block = BuiltInRegistries.BLOCK.getValue(Identifier.parse(want.id()));
        String itemId = J.str(req, "item", BuiltInRegistries.ITEM.getKey(block.asItem()).toString());
        ItemStack stack = item(itemId);
        JsonArray issues = new JsonArray();
        if (!(stack.getItem() instanceof BlockItem blockItem)) {
            throw new IllegalArgumentException(itemId + " does not place a block");
        }
        Chunks.ensure(level, pos);
        Chunks.settle();
        if (!level.getBlockState(pos).canBeReplaced()) {
            throw new IllegalArgumentException("something is already at " + pos.toShortString() + ": " + J.name(level.getBlockState(pos)));
        }

        Way best = null;
        BlockState bestState = null;
        int bestScore = Integer.MIN_VALUE;
        for (Way w : ways(level, pos)) {
            p.setItemInHand(InteractionHand.MAIN_HAND, stack.copy());
            p.setShiftKeyDown(w.sneak);
            aim(p, w.hit, w.look, w.pitch);
            BlockPlaceContext ctx = new BlockPlaceContext(p, InteractionHand.MAIN_HAND, p.getMainHandItem(), new BlockHitResult(w.hit, w.face, w.clicked, false));
            if (!ctx.getClickedPos().equals(pos) || !ctx.canPlace()) {
                continue;
            }
            BlockPlaceContext updated = blockItem.updatePlacementContext(ctx);
            if (updated == null || !updated.getClickedPos().equals(pos)) {
                continue;
            }
            BlockState s;
            try {
                s = (BlockState) PLACEMENT_STATE.invoke(blockItem, updated);
            } catch (ReflectiveOperationException e) {
                throw new IllegalStateException(e);
            }
            if (s == null) {
                continue;
            }
            int score = agreement(want, s) * 4 + (w.supported ? 2 : 0) + (w.pitch == 0 ? 1 : 0);
            if (score > bestScore) {
                best = w;
                bestState = s;
                bestScore = score;
            }
        }
        p.setShiftKeyDown(false);
        if (best == null) {
            issues.add("cannot_place");
            JsonObject o = new JsonObject();
            o.addProperty("state", J.name(level.getBlockState(pos)));
            o.add("issues", issues);
            return o;
        }
        if (!best.supported) {
            issues.add("nothing_to_click");
        }
        p.setItemInHand(InteractionHand.MAIN_HAND, stack.copy());
        p.setShiftKeyDown(best.sneak);
        aim(p, best.hit, best.look, best.pitch);
        InteractionResult r = p.gameMode.useItemOn(p, level, p.getMainHandItem(), InteractionHand.MAIN_HAND,
            new BlockHitResult(best.hit, best.face, best.clicked, false));
        p.setShiftKeyDown(false);
        if (!r.consumesAction()) {
            issues.add("placement_refused");
        }

        int uses = 0;
        BlockState now = level.getBlockState(pos);
        if (now.is(block) && !want.matches(now)) {
            BlockState first = now;
            p.setItemInHand(InteractionHand.MAIN_HAND, ItemStack.EMPTY);
            Direction face = Direction.UP;
            while (uses < 16 && !want.matches(now)) {
                aim(p, faceCenter(pos, face, 0.5), Direction.DOWN, 0);
                p.gameMode.useItemOn(p, level, ItemStack.EMPTY, InteractionHand.MAIN_HAND,
                    new BlockHitResult(faceCenter(pos, face, 0.5), face, pos, false));
                uses++;
                BlockState after = level.getBlockState(pos);
                if (after == now || after == first || !after.is(block)) {
                    now = after;
                    break;
                }
                now = after;
            }
        }
        if (!level.getBlockState(pos).is(block)) {
            issues.add("did_not_stay");
        } else if (!want.matches(level.getBlockState(pos))) {
            issues.add("state_differs");
        }

        JsonObject o = new JsonObject();
        o.addProperty("state", J.name(level.getBlockState(pos)));
        o.addProperty("placed", J.name(bestState));
        o.add("clicked", J.arr(best.clicked));
        o.addProperty("face", best.face.getName());
        o.addProperty("look", best.look.getName());
        o.addProperty("sneak", best.sneak);
        o.addProperty("uses", uses);
        o.add("issues", issues);
        return o;
    }

    /** How many of the wanted properties a placement state already has. */
    private static int agreement(J.Pattern want, BlockState s) {
        Map<String, String> have = J.Pattern.parse(J.name(s)).props();
        int n = 0;
        for (Map.Entry<String, String> e : want.props().entrySet()) {
            if (e.getValue().equals(have.get(e.getKey()))) {
                n++;
            }
        }
        return n;
    }

    /** Every click that could put a block at `pos`: each neighbour face, each way of looking. */
    private static List<Way> ways(ServerLevel level, BlockPos pos) {
        List<Way> out = new ArrayList<>();
        for (Direction face : Direction.values()) {
            BlockPos clicked = pos.relative(face.getOpposite());
            BlockState c = level.getBlockState(clicked);
            boolean supported = !c.isAir() && !c.canBeReplaced();
            BlockPos target = supported ? clicked : pos;
            boolean sneak = supported && interactive(c.getBlock());
            for (double up : face.getAxis() == Direction.Axis.Y ? new double[] {0.5} : new double[] {0.25, 0.75}) {
                Vec3 hit = faceCenter(pos, face.getOpposite(), up);
                for (Direction look : Direction.values()) {
                    for (float pitch : look.getAxis() == Direction.Axis.Y ? new float[] {0} : new float[] {0, 50, -50}) {
                        out.add(new Way(target, face, hit, look, pitch, sneak, supported));
                    }
                }
            }
        }
        return out;
    }

    /** Whether right-clicking the block does something, so a person sneaks to place against it. */
    private static boolean interactive(Block b) {
        return INTERACTIVE.computeIfAbsent(b.getClass(), c -> {
            for (Class<?> k = c; k != null && k != BlockBehaviour.class && k != Block.class; k = k.getSuperclass()) {
                for (Method m : k.getDeclaredMethods()) {
                    if (m.getName().equals("useWithoutItem") || m.getName().equals("useItemOn")) {
                        return true;
                    }
                }
            }
            return false;
        });
    }

    /** Breaks a block as a survival player with an empty hand or the given tool. */
    static JsonElement mine(JsonObject req) {
        ServerLevel level = Rdk.level();
        ServerPlayer p = player();
        BlockPos pos = J.pos(req.get("pos"));
        p.setItemInHand(InteractionHand.MAIN_HAND, item(J.str(req, "tool", null)));
        aim(p, Vec3.atCenterOf(pos), Direction.DOWN, 0);
        BlockState before = level.getBlockState(pos);
        boolean ok = p.gameMode.destroyBlock(pos);
        JsonObject o = new JsonObject();
        o.addProperty("broken", ok);
        o.addProperty("before", J.name(before));
        o.addProperty("after", J.name(level.getBlockState(pos)));
        return o;
    }

    static JsonElement useEntity(JsonObject req) {
        ServerPlayer p = player();
        Entity e = Ops.entity(req);
        p.setItemInHand(InteractionHand.MAIN_HAND, item(J.str(req, "item", null)));
        p.setShiftKeyDown(J.bool(req, "sneak", false));
        aim(p, e.position().add(0, e.getBbHeight() / 2, 0), Direction.DOWN, 0);
        InteractionResult r = p.interactOn(e, InteractionHand.MAIN_HAND, e.position());
        p.setShiftKeyDown(false);
        p.stopRiding();
        JsonObject o = Ops.describe(e, false);
        o.addProperty("result", r.getClass().getSimpleName().toLowerCase());
        return o;
    }

    /** Hits an entity with all the strength of the item in hand, looking at it from beside or above. */
    static JsonElement attack(JsonObject req) {
        player();
        Entity e = Ops.entity(req);
        ItemStack stack = item(J.str(req, "item", null));
        player.setItemInHand(InteractionHand.MAIN_HAND, stack);
        aim(player, e.position(), J.dir(req, "look", Direction.DOWN), 0);
        player.rested(stack, () -> player.attack(e));
        return Ops.describe(e, true);
    }

    /** A player with no client: only its digging and cooldowns tick, it never takes damage and opens no screens. */
    private static final class RdkPlayer extends ServerPlayer {
        RdkPlayer(ServerLevel level, GameProfile profile) {
            super(level.getServer(), level, profile, ClientInformation.createDefault());
            this.connection = new NoConnection(this);
        }

        @Override
        public void tick() {
            // A frozen game ticks its players all the same.
            if (Rdk.server.tickRateManager().runsNormally()) {
                gameMode.tick();
                getCooldowns().tick();
            }
        }

        /** Runs an attack as if `stack` had long been in hand, which only ticks bring about. */
        void rested(ItemStack stack, Runnable attack) {
            stack.forEachModifier(EquipmentSlot.MAINHAND, (attribute, modifier) -> {
                AttributeInstance own = getAttribute(attribute);
                if (own != null) {
                    own.addOrUpdateTransientModifier(modifier);
                }
            });
            attackStrengthTicker = 100;
            attack.run();
            stack.forEachModifier(EquipmentSlot.MAINHAND, (attribute, modifier) -> {
                AttributeInstance own = getAttribute(attribute);
                if (own != null) {
                    own.removeModifier(modifier.id());
                }
            });
        }

        @Override
        public boolean isInvulnerableTo(ServerLevel level, net.minecraft.world.damagesource.DamageSource source) {
            return true;
        }

        @Override
        public java.util.OptionalInt openMenu(net.minecraft.world.MenuProvider provider) {
            return java.util.OptionalInt.empty();
        }

        @Override
        public void awardStat(net.minecraft.stats.Stat<?> stat, int amount) {}

        @Override
        public void resetStat(net.minecraft.stats.Stat<?> stat) {}

        @Override
        public boolean startSleeping(BlockPos pos) {
            return false;
        }
    }

    private static final class NoConnection extends net.minecraft.server.network.ServerGamePacketListenerImpl {
        NoConnection(ServerPlayer player) {
            super(player.level().getServer(), new net.minecraft.network.Connection(net.minecraft.network.protocol.PacketFlow.CLIENTBOUND), player,
                net.minecraft.server.network.CommonListenerCookie.createInitial(player.getGameProfile(), false));
        }

        @Override
        public void send(net.minecraft.network.protocol.Packet<?> packet, io.netty.channel.ChannelFutureListener listener) {}
    }
}

package rdk;

import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import net.fabricmc.loader.api.FabricLoader;
import org.objectweb.asm.tree.AbstractInsnNode;
import org.objectweb.asm.tree.ClassNode;
import org.objectweb.asm.tree.MethodInsnNode;
import org.objectweb.asm.tree.MethodNode;
import org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin;
import org.spongepowered.asm.mixin.extensibility.IMixinInfo;

/**
 * Finds which hooks of {@link Causes} the game really calls. They are optional, since a mod may have
 * replaced the code they sit in and the bench has to start anyway; one that is not called is told of
 * with the record instead.
 */
public final class CausesPlugin implements IMixinConfigPlugin {
    /** Each hook, and what the record lacks without it. */
    private static final Map<String, String> HOOKS = new LinkedHashMap<>();
    private static final Set<String> CALLED = new HashSet<>();

    static {
        HOOKS.put("levelTick", "the recording does not end after its ticks");
        HOOKS.put("setBlock", "changes made while a block is set are not linked to it");
        HOOKS.put("blockSet", "changes made after a block is set are linked to it wrongly");
        HOOKS.put("changed", "no block change is recorded");
        HOOKS.put("sectionWritten", "blocks written past Level.setBlock go unnoticed");
        HOOKS.put("updateQueued", "neighbour and shape updates have no cause");
        HOOKS.put("update", "neighbour and shape updates are not told from direct changes");
        HOOKS.put("updated", "what follows an update is linked to it wrongly");
        HOOKS.put("shapeSent", "shape updates are not linked to the block that sent them");
        String told = "updates a block sends after it changed may be linked to what came before the change";
        for (String h : new String[] {"removalTells", "removalTold", "shapesTold", "shapesDone", "outputTells", "outputTold"}) {
            HOOKS.put(h, told);
        }
        HOOKS.put("wireSpeaks", "in the redstone experiment " + told);
        HOOKS.put("wireSpoke", "in the redstone experiment " + told);
        for (String h : new String[] {"dragonFight", "dragonFought", "raids", "raidsDone", "thunder", "thunderDone", "spawners", "spawnersDone", "playerTick", "playerTicked"}) {
            HOOKS.put(h, "a part of the game's tick is not named as a cause");
        }
        HOOKS.put("scheduled", "scheduled ticks have no cause");
        HOOKS.put("due", "scheduled ticks have no cause");
        HOOKS.put("blockTick", "scheduled block ticks are missing");
        HOOKS.put("blockTicked", "what follows a scheduled block tick is linked to it wrongly");
        HOOKS.put("fluidTick", "scheduled fluid ticks are missing");
        HOOKS.put("fluidTicked", "what follows a scheduled fluid tick is linked to it wrongly");
        HOOKS.put("eventQueued", "block events have no cause");
        HOOKS.put("eventDue", "block events have no cause");
        HOOKS.put("event", "block events are missing");
        HOOKS.put("eventRan", "what follows a block event is linked to it wrongly");
        HOOKS.put("blockEntityMade", "block entities have no cause");
        HOOKS.put("blockEntityTick", "block entity ticks are missing");
        HOOKS.put("blockEntityTicked", "what follows a block entity tick is linked to it wrongly");
        HOOKS.put("entityMade", "entities have no cause");
        HOOKS.put("entityTick", "entity ticks are missing");
        HOOKS.put("entityTicked", "what follows an entity tick is linked to it wrongly");
        HOOKS.put("chunkTick", "a chunk's ticks may be linked to what ran before");
        HOOKS.put("randomTick", "random ticks of blocks are missing");
        HOOKS.put("randomTicked", "what follows a random tick is linked to it wrongly");
        HOOKS.put("fluidRandomTick", "random ticks of fluids are missing");
        HOOKS.put("fluidRandomTicked", "what follows a fluid's random tick is linked to it wrongly");
        HOOKS.put("weather", "snow, ice and rain are missing as causes");
        HOOKS.put("weatherDone", "what follows the weather is linked to it wrongly");
        HOOKS.put("useItemOn", "a player's clicks on blocks are missing");
        HOOKS.put("useItem", "a player's use of items is missing");
        HOOKS.put("destroyBlock", "a player's breaking of blocks is missing");
        HOOKS.put("interactOn", "a player's clicks on entities are missing");
        HOOKS.put("attack", "a player's attacks are missing");
        HOOKS.put("command", "commands are missing");
        HOOKS.put("function", "functions are missing");
        if (FabricLoader.getInstance().isModLoaded("alternate-current")) {
            HOOKS.put("wireSet", "Alternate Current's wire changes are missing");
            for (String h : new String[] {"wireTells", "wireTold", "wireShapes", "wireShaped"}) {
                HOOKS.put(h, "what Alternate Current's wires tell their neighbours is not linked to the wire");
            }
        }
    }

    /** The classes the hooks sit in that the game may not have loaded yet. */
    private static final String[] TARGETS = {
        "net.minecraft.world.level.chunk.LevelChunk$BoundTickingBlockEntity",
        "net.minecraft.world.level.redstone.CollectingNeighborUpdater",
        "net.minecraft.server.level.ServerPlayerGameMode",
        "net.minecraft.world.entity.player.Player",
        "net.minecraft.server.ServerFunctionManager",
        "net.minecraft.world.level.redstone.ExperimentalRedstoneWireEvaluator",
        "net.minecraft.world.entity.raid.Raids",
        "net.minecraft.world.level.dimension.end.EnderDragonFight",
        "net.minecraft.server.level.ServerPlayer",
        "alternate.current.wire.LevelHelper",
        "alternate.current.wire.WireHandler",
    };

    /** Loads what the hooks sit in, so that {@link #missing} speaks of all of them. */
    static void loadTargets() {
        for (String t : TARGETS) {
            try {
                Class.forName(t, false, CausesPlugin.class.getClassLoader());
            } catch (ClassNotFoundException e) {
                Rdk.LOG.debug("not loaded for cause hooks: {}", t);
            }
        }
    }

    /** What the record lacks because a hook is not called, in words. */
    static List<String> missing() {
        return HOOKS.entrySet().stream()
            .filter(h -> !CALLED.contains(h.getKey()))
            .map(h -> "the hook `" + h.getKey() + "` did not fit this game: " + h.getValue())
            .toList();
    }

    /** Mixin puts a handler into its target under a longer name that ends in its own. */
    static final String PREFIX = "rdk$cause$";

    @Override
    public void postApply(String target, ClassNode node, String mixin, IMixinInfo info) {
        for (MethodNode m : node.methods) {
            for (AbstractInsnNode i : m.instructions) {
                if (i instanceof MethodInsnNode call) {
                    int at = call.name.indexOf(PREFIX);
                    if (at >= 0) {
                        CALLED.add(call.name.substring(at + PREFIX.length()));
                    }
                }
            }
        }
    }

    @Override
    public void onLoad(String mixinPackage) {}

    @Override
    public String getRefMapperConfig() {
        return null;
    }

    @Override
    public boolean shouldApplyMixin(String target, String mixin) {
        return true;
    }

    @Override
    public void acceptTargets(Set<String> mine, Set<String> others) {}

    @Override
    public List<String> getMixins() {
        return null;
    }

    @Override
    public void preApply(String target, ClassNode node, String mixin, IMixinInfo info) {}
}

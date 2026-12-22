package rdk;

import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import org.objectweb.asm.tree.AbstractInsnNode;
import org.objectweb.asm.tree.ClassNode;
import org.objectweb.asm.tree.MethodInsnNode;
import org.objectweb.asm.tree.MethodNode;
import org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin;
import org.spongepowered.asm.mixin.extensibility.IMixinInfo;

/**
 * Finds which hooks of {@link Timing} the game calls. They are optional, as a mod may have replaced
 * the code they sit in; a time without its hook would read as nothing at all, so it is told of.
 */
public final class TimingPlugin implements IMixinConfigPlugin {
    private static final String PREFIX = "rdk$time$";

    private static final Map<String, String> HOOKS = new LinkedHashMap<>();
    private static final Set<String> CALLED = new HashSet<>();

    static {
        HOOKS.put("levelStart", "nothing is timed");
        HOOKS.put("levelEnd", "nothing is timed");
        HOOKS.put("ticksStart", "scheduled ticks count as `other`");
        HOOKS.put("ticksEnd", "scheduled ticks and what follows them are mixed up");
        HOOKS.put("chunksStart", "random ticks and sending count as `other`");
        HOOKS.put("chunksEnd", "random ticks and what follows them are mixed up");
        HOOKS.put("eventsStart", "block events count as `other`");
        HOOKS.put("eventsEnd", "block events and what follows them are mixed up");
        HOOKS.put("entitiesStart", "entities count as `other`");
        HOOKS.put("entitiesEnd", "entities and what follows them are mixed up");
        HOOKS.put("blockEntitiesStart", "block entities count as `other`");
        HOOKS.put("blockEntitiesEnd", "block entities and what follows them are mixed up");
        HOOKS.put("updatesStart", "neighbour updates count to what sent them");
        HOOKS.put("updatesEnd", "neighbour updates and what follows them are mixed up");
        HOOKS.put("blockTick", "single scheduled ticks are missing");
        HOOKS.put("blockTickEnd", "single scheduled ticks are missing");
        HOOKS.put("fluidTick", "single fluid ticks are missing");
        HOOKS.put("fluidTickEnd", "single fluid ticks are missing");
        HOOKS.put("event", "single block events are missing");
        HOOKS.put("eventEnd", "single block events are missing");
        HOOKS.put("entity", "single entities are missing");
        HOOKS.put("entityEnd", "single entities are missing");
        HOOKS.put("blockEntity", "single block entities are missing");
        HOOKS.put("blockEntityEnd", "single block entities are missing");
    }

    /** The classes with hooks that the game may not have loaded yet. */
    private static final String[] TARGETS = {
        "net.minecraft.world.level.chunk.LevelChunk$BoundTickingBlockEntity",
        "net.minecraft.world.level.redstone.CollectingNeighborUpdater",
        "net.minecraft.world.level.entity.EntityTickList",
        "net.minecraft.world.ticks.LevelTicks",
    };

    static void loadTargets() {
        for (String t : TARGETS) {
            try {
                Class.forName(t, false, TimingPlugin.class.getClassLoader());
            } catch (ClassNotFoundException e) {
                Rdk.LOG.warn("the game has no {}", t);
            }
        }
    }

    /** What the times lack because a hook is not called, in words. */
    static List<String> missing() {
        return HOOKS.entrySet().stream()
            .filter(h -> !CALLED.contains(h.getKey()))
            .map(h -> "the hook `" + h.getKey() + "` did not fit this game: " + h.getValue())
            .toList();
    }

    /** Mixin puts a handler into its target under a longer name that ends in its own. */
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

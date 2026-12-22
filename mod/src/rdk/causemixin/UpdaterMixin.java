package rdk.causemixin;

import java.util.ArrayDeque;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.redstone.CollectingNeighborUpdater;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Coerce;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import rdk.Causes;

/**
 * Neighbour and shape updates, which wait in a queue: each runs on behalf of what queued it.
 *
 * The queue's own types are private, so the update is taken from it instead of from a parameter.
 */
@Mixin(CollectingNeighborUpdater.class)
abstract class UpdaterMixin {
    private static final String RUN =
        "Lnet/minecraft/world/level/redstone/CollectingNeighborUpdater$NeighborUpdates;runNext(Lnet/minecraft/world/level/Level;)Z";
    private static final String ADD = "Ljava/util/List;add(Ljava/lang/Object;)Z";
    private static final String PUSH = "Ljava/util/ArrayDeque;push(Ljava/lang/Object;)V";

    @Shadow @Final private Level level;
    @Shadow @Final private ArrayDeque<?> stack;
    @Shadow @Final private java.util.List<?> addedThisLayer;
    @Shadow private int count;

    /** Once the update is in one of the two lists: the other holds nothing newer. */
    @Inject(method = "addAndRun", at = {
        @At(value = "INVOKE", target = ADD, shift = At.Shift.AFTER),
        @At(value = "INVOKE", target = PUSH, shift = At.Shift.AFTER)
    })
    private void rdk$cause$updateQueued(BlockPos pos, @Coerce Object update, CallbackInfo ci) {
        if (Causes.on) {
            Causes.updateQueued(level, pos, addedThisLayer.isEmpty() ? stack.peek() : addedThisLayer.getLast());
        }
    }

    @Inject(method = "addAndRun", at = @At("RETURN"))
    private void rdk$cause$updatesDone(CallbackInfo ci) {
        if (Causes.on && count == 0) {
            Causes.updatesDone(level);
        }
    }

    @Inject(method = "runUpdates", at = @At(value = "INVOKE", target = RUN))
    private void rdk$cause$update(CallbackInfo ci) {
        if (Causes.on) {
            Causes.update(level, stack.peek());
        }
    }

    @Inject(method = "runUpdates", at = @At(value = "INVOKE", target = RUN, shift = At.Shift.AFTER))
    private void rdk$cause$updated(CallbackInfo ci) {
        if (Causes.on) {
            Causes.updated(level);
        }
    }

    @Inject(method = "shapeUpdate", at = @At("HEAD"))
    private void rdk$cause$shapeSent(Direction toward, BlockState state, BlockPos pos, BlockPos from, int flags, int limit, CallbackInfo ci) {
        if (Causes.on) {
            Causes.shapeSent(level, from);
        }
    }
}

package rdk.mixin;

import net.minecraft.core.BlockPos;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.world.level.block.state.BlockState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Pseudo;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
import rdk.Trace;

/**
 * Records the wire changes Alternate Current writes straight into chunk sections, which skip
 * `Level.setBlock` and so the usual trace hook. Applies only when Alternate Current is loaded.
 */
@Pseudo
@Mixin(targets = "alternate.current.wire.LevelHelper", remap = false)
abstract class AlternateCurrentMixin {
    private static BlockState rdk$before;

    @Inject(method = "setWireState", at = @At("HEAD"), require = 0)
    private static void rdk$before(ServerLevel level, BlockPos pos, BlockState state, boolean shapes, CallbackInfoReturnable<Boolean> ci) {
        rdk$before = level.getBlockState(pos);
    }

    @Inject(
        method = "setWireState",
        at = @At(value = "INVOKE", target = "Lnet/minecraft/server/level/ServerChunkCache;blockChanged(Lnet/minecraft/core/BlockPos;)V"),
        require = 0)
    private static void rdk$set(ServerLevel level, BlockPos pos, BlockState state, boolean shapes, CallbackInfoReturnable<Boolean> ci) {
        Trace.record(level, pos, rdk$before, level.getBlockState(pos));
    }
}

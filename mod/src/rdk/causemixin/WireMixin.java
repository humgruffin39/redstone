package rdk.causemixin;

import net.minecraft.core.BlockPos;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.world.level.block.state.BlockState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.Pseudo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
import rdk.Causes;

/**
 * The wire changes Alternate Current writes straight into chunk sections, linked to the update that
 * reached the wire, as the simulator's port of it links them. Applies only where it is loaded.
 */
@Pseudo
@Mixin(targets = "alternate.current.wire.LevelHelper", remap = false)
abstract class WireMixin {
    private static BlockState rdk$was;

    @Inject(method = "setWireState", at = @At("HEAD"))
    private static void rdk$cause$wire(ServerLevel level, BlockPos pos, BlockState state, boolean shapes, CallbackInfoReturnable<Boolean> ci) {
        if (Causes.on) {
            rdk$was = level.getBlockState(pos);
        }
    }

    @Inject(
        method = "setWireState",
        at = @At(value = "INVOKE", target = "Lnet/minecraft/server/level/ServerChunkCache;blockChanged(Lnet/minecraft/core/BlockPos;)V"))
    private static void rdk$cause$wireSet(ServerLevel level, BlockPos pos, BlockState state, boolean shapes, CallbackInfoReturnable<Boolean> ci) {
        if (Causes.on) {
            Causes.writtenDirectly(level, pos, rdk$was, level.getBlockState(pos));
        }
    }
}

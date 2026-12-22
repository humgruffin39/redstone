package rdk.causemixin;

import net.minecraft.core.BlockPos;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.util.RandomSource;
import net.minecraft.world.level.material.FluidState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import rdk.Causes;

/** Named by the fluid's block, as the simulator names it. */
@Mixin(FluidState.class)
abstract class FluidStateMixin {
    @Inject(method = "randomTick", at = @At("HEAD"))
    private void rdk$cause$fluidRandomTick(ServerLevel level, BlockPos pos, RandomSource random, CallbackInfo ci) {
        if (Causes.on) {
            Causes.randomTick(level, pos, ((FluidState) (Object) this).createLegacyBlock());
        }
    }

    @Inject(method = "randomTick", at = @At("RETURN"))
    private void rdk$cause$fluidRandomTicked(ServerLevel level, BlockPos pos, RandomSource random, CallbackInfo ci) {
        if (Causes.on) {
            Causes.randomTicked(level);
        }
    }
}

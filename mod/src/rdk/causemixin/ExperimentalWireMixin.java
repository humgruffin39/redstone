package rdk.causemixin;

import net.minecraft.core.BlockPos;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.redstone.ExperimentalRedstoneWireEvaluator;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import rdk.Causes;

/** Each wire of a run updates its neighbours once all of them have changed. */
@Mixin(ExperimentalRedstoneWireEvaluator.class)
abstract class ExperimentalWireMixin {
    @Inject(method = "lambda$causeNeighborUpdates$0", at = @At("HEAD"))
    private void rdk$cause$wireSpeaks(Level level, BlockPos pos, int packed, CallbackInfo ci) {
        if (Causes.on) {
            Causes.speaks(level, pos);
        }
    }

    @Inject(method = "lambda$causeNeighborUpdates$0", at = @At("RETURN"))
    private void rdk$cause$wireSpoke(Level level, BlockPos pos, int packed, CallbackInfo ci) {
        if (Causes.on) {
            Causes.spoke(level);
        }
    }
}

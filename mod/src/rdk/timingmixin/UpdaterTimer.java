package rdk.timingmixin;

import net.minecraft.world.level.redstone.CollectingNeighborUpdater;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import rdk.Timing;

/** One run takes every update that follows from the first, so a run is never inside another. */
@Mixin(CollectingNeighborUpdater.class)
abstract class UpdaterTimer {
    @Inject(method = "runUpdates", at = @At("HEAD"))
    private void rdk$time$updatesStart(CallbackInfo ci) {
        Timing.updatesStart();
    }

    @Inject(method = "runUpdates", at = @At("RETURN"))
    private void rdk$time$updatesEnd(CallbackInfo ci) {
        Timing.updatesEnd();
    }
}

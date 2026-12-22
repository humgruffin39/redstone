package rdk.timingmixin;

import net.minecraft.world.level.Level;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import rdk.Timing;

@Mixin(Level.class)
abstract class LevelTimer {
    @Inject(method = "tickBlockEntities", at = @At("HEAD"))
    private void rdk$time$blockEntitiesStart(CallbackInfo ci) {
        Timing.enter(Timing.BLOCK_ENTITIES);
    }

    @Inject(method = "tickBlockEntities", at = @At("RETURN"))
    private void rdk$time$blockEntitiesEnd(CallbackInfo ci) {
        Timing.leave();
    }
}

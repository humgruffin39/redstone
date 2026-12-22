package rdk.timingmixin;

import java.util.function.BooleanSupplier;
import net.minecraft.server.level.ServerChunkCache;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import rdk.Timing;

@Mixin(ServerChunkCache.class)
abstract class ChunkCacheTimer {
    @Inject(method = "tick(Ljava/util/function/BooleanSupplier;Z)V", at = @At("HEAD"))
    private void rdk$time$chunksStart(BooleanSupplier haveTime, boolean tickChunks, CallbackInfo ci) {
        Timing.enter(Timing.CHUNKS);
    }

    @Inject(method = "tick(Ljava/util/function/BooleanSupplier;Z)V", at = @At("RETURN"))
    private void rdk$time$chunksEnd(BooleanSupplier haveTime, boolean tickChunks, CallbackInfo ci) {
        Timing.leave();
    }
}

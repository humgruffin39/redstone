package rdk.timingmixin;

import java.util.function.BiConsumer;
import net.minecraft.core.BlockPos;
import net.minecraft.world.ticks.LevelTicks;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import rdk.Timing;

@Mixin(LevelTicks.class)
abstract class LevelTicksTimer<T> {
    @Inject(method = "tick", at = @At("HEAD"))
    private void rdk$time$ticksStart(long now, int most, BiConsumer<BlockPos, T> output, CallbackInfo ci) {
        Timing.ticks((LevelTicks<?>) (Object) this);
    }

    @Inject(method = "tick", at = @At("RETURN"))
    private void rdk$time$ticksEnd(long now, int most, BiConsumer<BlockPos, T> output, CallbackInfo ci) {
        Timing.leave();
    }
}

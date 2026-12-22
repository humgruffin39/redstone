package rdk.causemixin;

import java.util.List;
import java.util.function.BiConsumer;
import net.minecraft.core.BlockPos;
import net.minecraft.world.ticks.LevelTicks;
import net.minecraft.world.ticks.ScheduledTick;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import rdk.Causes;

/** Ties a scheduled tick to what scheduled it, by the tick itself. */
@Mixin(LevelTicks.class)
abstract class LevelTicksMixin<T> {
    @Shadow @Final private List<ScheduledTick<T>> alreadyRunThisTick;

    @SuppressWarnings("unchecked")
    @Inject(method = "schedule", at = @At("HEAD"))
    private void rdk$cause$scheduled(ScheduledTick<T> tick, CallbackInfo ci) {
        if (Causes.on) {
            Causes.scheduled((LevelTicks<T>) (Object) this, tick);
        }
    }

    /** The tick has just been put at the end of the list of those run. */
    @Inject(
        method = "runCollectedTicks",
        at = @At(value = "INVOKE", target = "Ljava/util/function/BiConsumer;accept(Ljava/lang/Object;Ljava/lang/Object;)V"))
    private void rdk$cause$due(BiConsumer<BlockPos, T> run, CallbackInfo ci) {
        if (Causes.on) {
            Causes.due((LevelTicks<?>) (Object) this, alreadyRunThisTick.getLast());
        }
    }
}

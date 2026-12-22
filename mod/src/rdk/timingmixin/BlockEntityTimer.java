package rdk.timingmixin;

import net.minecraft.world.level.block.entity.BlockEntity;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import rdk.Timing;

/** A block entity that Lithium put to sleep has another ticker, so it is not timed: it costs next to nothing. */
@Mixin(targets = "net.minecraft.world.level.chunk.LevelChunk$BoundTickingBlockEntity")
abstract class BlockEntityTimer {
    @Shadow
    @Final
    private BlockEntity blockEntity;

    @Inject(method = "tick()V", at = @At("HEAD"))
    private void rdk$time$blockEntity(CallbackInfo ci) {
        Timing.blockEntity(this.blockEntity);
    }

    @Inject(method = "tick()V", at = @At("RETURN"))
    private void rdk$time$blockEntityEnd(CallbackInfo ci) {
        Timing.itemEnd();
    }
}

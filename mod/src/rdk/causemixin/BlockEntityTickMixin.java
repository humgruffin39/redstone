package rdk.causemixin;

import net.minecraft.world.level.block.entity.BlockEntity;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import rdk.Causes;

/** Moonrise and Lithium replace the loop over block entities, but both end up here for each. */
@Mixin(targets = "net.minecraft.world.level.chunk.LevelChunk$BoundTickingBlockEntity")
abstract class BlockEntityTickMixin {
    private static final String TICK =
        "Lnet/minecraft/world/level/block/entity/BlockEntityTicker;tick(Lnet/minecraft/world/level/Level;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/block/entity/BlockEntity;)V";

    @Shadow @Final private BlockEntity blockEntity;

    @Inject(method = "tick", at = @At(value = "INVOKE", target = TICK))
    private void rdk$cause$blockEntityTick(CallbackInfo ci) {
        if (Causes.on) {
            Causes.blockEntityTick(blockEntity);
        }
    }

    @Inject(method = "tick", at = @At(value = "INVOKE", target = TICK, shift = At.Shift.AFTER))
    private void rdk$cause$blockEntityTicked(CallbackInfo ci) {
        if (Causes.on) {
            Causes.blockEntityTicked(blockEntity);
        }
    }
}

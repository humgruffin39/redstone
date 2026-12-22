package rdk.causemixin;

import net.minecraft.core.BlockPos;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
import rdk.Causes;

/** What happens while a block is set belongs to that change. */
@Mixin(Level.class)
abstract class LevelMixin {
    private static final String SET = "setBlock(Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/state/BlockState;II)Z";

    @Inject(method = SET, at = @At("HEAD"))
    private void rdk$cause$setBlock(BlockPos pos, BlockState state, int flags, int limit, CallbackInfoReturnable<Boolean> ci) {
        if (Causes.on) {
            Causes.setBlock((Level) (Object) this, pos, state);
        }
    }

    @Inject(method = SET, at = @At("RETURN"))
    private void rdk$cause$blockSet(BlockPos pos, BlockState state, int flags, int limit, CallbackInfoReturnable<Boolean> ci) {
        if (Causes.on) {
            Causes.blockSet((Level) (Object) this);
        }
    }

    @Inject(method = "updateNeighbourForOutputSignal", at = @At("HEAD"))
    private void rdk$cause$outputTells(BlockPos pos, Block block, CallbackInfo ci) {
        if (Causes.on) {
            Causes.speaks(this, pos);
        }
    }

    @Inject(method = "updateNeighbourForOutputSignal", at = @At("RETURN"))
    private void rdk$cause$outputTold(BlockPos pos, Block block, CallbackInfo ci) {
        if (Causes.on) {
            Causes.spoke(this);
        }
    }
}

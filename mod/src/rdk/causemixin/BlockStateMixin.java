package rdk.causemixin;

import net.minecraft.core.BlockPos;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.util.RandomSource;
import net.minecraft.world.level.LevelAccessor;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import rdk.Causes;

/** Hooked on the state and not in `ServerLevel.tickChunk`, whose loop Moonrise replaces. */
@Mixin(BlockBehaviour.BlockStateBase.class)
abstract class BlockStateMixin {
    @Inject(method = "randomTick", at = @At("HEAD"))
    private void rdk$cause$randomTick(ServerLevel level, BlockPos pos, RandomSource random, CallbackInfo ci) {
        if (Causes.on) {
            Causes.randomTick(level, pos, (BlockState) (Object) this);
        }
    }

    @Inject(method = "randomTick", at = @At("RETURN"))
    private void rdk$cause$randomTicked(ServerLevel level, BlockPos pos, RandomSource random, CallbackInfo ci) {
        if (Causes.on) {
            Causes.randomTicked(level);
        }
    }

    @Inject(method = "affectNeighborsAfterRemoval", at = @At("HEAD"))
    private void rdk$cause$removalTells(ServerLevel level, BlockPos pos, boolean moved, CallbackInfo ci) {
        if (Causes.on) {
            Causes.speaks(level, pos);
        }
    }

    @Inject(method = "affectNeighborsAfterRemoval", at = @At("RETURN"))
    private void rdk$cause$removalTold(ServerLevel level, BlockPos pos, boolean moved, CallbackInfo ci) {
        if (Causes.on) {
            Causes.spoke(level);
        }
    }

    @Inject(method = "updateIndirectNeighbourShapes(Lnet/minecraft/world/level/LevelAccessor;Lnet/minecraft/core/BlockPos;II)V", at = @At("HEAD"))
    private void rdk$cause$shapesTold(LevelAccessor level, BlockPos pos, int flags, int limit, CallbackInfo ci) {
        if (Causes.on) {
            Causes.speaks(level, pos);
        }
    }

    @Inject(method = "updateIndirectNeighbourShapes(Lnet/minecraft/world/level/LevelAccessor;Lnet/minecraft/core/BlockPos;II)V", at = @At("RETURN"))
    private void rdk$cause$shapesDone(LevelAccessor level, BlockPos pos, int flags, int limit, CallbackInfo ci) {
        if (Causes.on) {
            Causes.spoke(level);
        }
    }
}

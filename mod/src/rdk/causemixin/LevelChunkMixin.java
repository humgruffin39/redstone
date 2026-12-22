package rdk.causemixin;

import net.minecraft.world.level.Level;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.chunk.LevelChunk;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import rdk.Causes;

/** What made a block entity is what its ticks go back to. */
@Mixin(LevelChunk.class)
abstract class LevelChunkMixin {
    @Shadow @Final private Level level;

    @Inject(method = "setBlockEntity", at = @At("HEAD"))
    private void rdk$cause$blockEntityMade(BlockEntity be, CallbackInfo ci) {
        if (Causes.on) {
            Causes.blockEntityMade(level, be);
        }
    }
}

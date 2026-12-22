package rdk.causemixin;

import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.chunk.LevelChunkSection;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
import rdk.Causes;

/** Every write of a block ends here, so one that did not come through `Level.setBlock` shows. */
@Mixin(LevelChunkSection.class)
abstract class SectionMixin {
    @Inject(
        method = "setBlockState(IIILnet/minecraft/world/level/block/state/BlockState;Z)Lnet/minecraft/world/level/block/state/BlockState;",
        at = @At("HEAD"))
    private void rdk$cause$sectionWritten(int x, int y, int z, BlockState state, boolean lock, CallbackInfoReturnable<BlockState> ci) {
        if (Causes.on) {
            Causes.sectionWritten();
        }
    }
}

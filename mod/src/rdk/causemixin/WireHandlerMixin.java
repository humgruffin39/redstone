package rdk.causemixin;

import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Pseudo;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Coerce;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import rdk.Causes;

/** Alternate Current's wires update their neighbours past the game's updater. */
@Pseudo
@Mixin(targets = "alternate.current.wire.WireHandler", remap = false)
abstract class WireHandlerMixin {
    @Shadow @Final private ServerLevel level;

    @Inject(method = "updateBlock", at = @At("HEAD"))
    private void rdk$cause$wireTells(@Coerce Object node, BlockPos pos, Block block, CallbackInfo ci) {
        if (Causes.on) {
            Causes.wireTells(level, pos, false);
        }
    }

    @Inject(method = "updateBlock", at = @At("RETURN"))
    private void rdk$cause$wireTold(@Coerce Object node, BlockPos pos, Block block, CallbackInfo ci) {
        if (Causes.on) {
            Causes.wireTold(level);
        }
    }

    @Inject(method = "updateShape", at = @At("HEAD"))
    private void rdk$cause$wireShapes(@Coerce Object node, Direction side, BlockPos pos, BlockState state, CallbackInfo ci) {
        if (Causes.on) {
            Causes.wireTells(level, pos, true);
        }
    }

    @Inject(method = "updateShape", at = @At("RETURN"))
    private void rdk$cause$wireShaped(@Coerce Object node, Direction side, BlockPos pos, BlockState state, CallbackInfo ci) {
        if (Causes.on) {
            Causes.wireTold(level);
        }
    }
}

package rdk.mixin;

import java.util.function.BooleanSupplier;
import net.minecraft.core.BlockPos;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.chunk.LevelChunk;
import net.minecraft.world.level.material.Fluid;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import rdk.Rdk;
import rdk.Trace;

/** Records block changes and marks which part of the tick the game is in. */
@Mixin(ServerLevel.class)
abstract class ServerLevelMixin {
    @Inject(method = "updatePOIOnBlockStateChange", at = @At("HEAD"))
    private void rdk$changed(BlockPos pos, BlockState from, BlockState to, CallbackInfo ci) {
        Trace.record((ServerLevel) (Object) this, pos, from, to);
    }

    @Inject(method = "addDuringTeleport", at = @At("HEAD"))
    private void rdk$crossed(Entity entity, CallbackInfo ci) {
        Trace.crossed(entity);
    }

    /** Every dimension's tick begins in no particular part, whatever the one before ended in. */
    @Inject(method = "tick", at = @At("HEAD"), cancellable = true)
    private void rdk$tick(BooleanSupplier haveTime, CallbackInfo ci) {
        if (Rdk.still()) {
            ci.cancel();
            return;
        }
        Rdk.phase("tick");
    }

    @Inject(method = "tickBlock", at = @At("HEAD"))
    private void rdk$blockTick(BlockPos pos, Block type, CallbackInfo ci) {
        Rdk.phase("block_tick");
    }

    @Inject(method = "tickFluid", at = @At("HEAD"))
    private void rdk$fluidTick(BlockPos pos, Fluid type, CallbackInfo ci) {
        Rdk.phase("fluid_tick");
    }

    @Inject(method = "tickChunk", at = @At("HEAD"))
    private void rdk$randomTick(LevelChunk chunk, int speed, CallbackInfo ci) {
        Rdk.phase("random_tick");
    }

    @Inject(method = "runBlockEvents", at = @At("HEAD"))
    private void rdk$blockEvents(CallbackInfo ci) {
        Rdk.phase("block_event");
    }

    @Inject(method = "tickNonPassenger", at = @At("HEAD"))
    private void rdk$entity(Entity entity, CallbackInfo ci) {
        Rdk.phase("entity");
    }
}

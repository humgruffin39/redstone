package rdk.timingmixin;

import java.util.function.BooleanSupplier;
import net.minecraft.core.BlockPos;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.level.BlockEventData;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.material.Fluid;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
import rdk.Timing;

@Mixin(ServerLevel.class)
abstract class ServerLevelTimer {
    @Inject(method = "tick", at = @At("HEAD"))
    private void rdk$time$levelStart(BooleanSupplier haveTime, CallbackInfo ci) {
        Timing.tickStart((ServerLevel) (Object) this);
    }

    @Inject(method = "tick", at = @At("RETURN"))
    private void rdk$time$levelEnd(BooleanSupplier haveTime, CallbackInfo ci) {
        Timing.tickEnd((ServerLevel) (Object) this);
    }

    @Inject(method = "runBlockEvents", at = @At("HEAD"))
    private void rdk$time$eventsStart(CallbackInfo ci) {
        Timing.enter(Timing.BLOCK_EVENTS);
    }

    @Inject(method = "runBlockEvents", at = @At("RETURN"))
    private void rdk$time$eventsEnd(CallbackInfo ci) {
        Timing.leave();
    }

    @Inject(method = "tickBlock", at = @At("HEAD"))
    private void rdk$time$blockTick(BlockPos pos, Block type, CallbackInfo ci) {
        Timing.blockTick(pos, type);
    }

    @Inject(method = "tickBlock", at = @At("RETURN"))
    private void rdk$time$blockTickEnd(BlockPos pos, Block type, CallbackInfo ci) {
        Timing.itemEnd();
    }

    @Inject(method = "tickFluid", at = @At("HEAD"))
    private void rdk$time$fluidTick(BlockPos pos, Fluid type, CallbackInfo ci) {
        Timing.fluidTick(pos, type);
    }

    @Inject(method = "tickFluid", at = @At("RETURN"))
    private void rdk$time$fluidTickEnd(BlockPos pos, Fluid type, CallbackInfo ci) {
        Timing.itemEnd();
    }

    @Inject(method = "doBlockEvent", at = @At("HEAD"))
    private void rdk$time$event(BlockEventData event, CallbackInfoReturnable<Boolean> ci) {
        Timing.blockEvent(event.pos(), event.block());
    }

    @Inject(method = "doBlockEvent", at = @At("RETURN"))
    private void rdk$time$eventEnd(BlockEventData event, CallbackInfoReturnable<Boolean> ci) {
        Timing.itemEnd();
    }

    @Inject(method = "tickNonPassenger", at = @At("HEAD"))
    private void rdk$time$entity(Entity entity, CallbackInfo ci) {
        Timing.entity(entity);
    }

    @Inject(method = "tickNonPassenger", at = @At("RETURN"))
    private void rdk$time$entityEnd(Entity entity, CallbackInfo ci) {
        Timing.itemEnd();
    }
}

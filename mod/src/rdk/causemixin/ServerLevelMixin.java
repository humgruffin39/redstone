package rdk.causemixin;

import java.util.function.BooleanSupplier;
import net.minecraft.core.BlockPos;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.level.BlockEventData;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.chunk.LevelChunk;
import net.minecraft.world.level.material.Fluid;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
import rdk.Causes;

/** Where the parts of a dimension's tick begin and end, and where events and entities join it. */
@Mixin(ServerLevel.class)
abstract class ServerLevelMixin {
    private static final String TICK =
        "Lnet/minecraft/world/level/block/state/BlockState;tick(Lnet/minecraft/server/level/ServerLevel;Lnet/minecraft/core/BlockPos;Lnet/minecraft/util/RandomSource;)V";
    private static final String FLUID_TICK =
        "Lnet/minecraft/world/level/material/FluidState;tick(Lnet/minecraft/server/level/ServerLevel;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/state/BlockState;)V";
    private static final String EVENT =
        "Lnet/minecraft/world/level/block/state/BlockState;triggerEvent(Lnet/minecraft/world/level/Level;Lnet/minecraft/core/BlockPos;II)Z";

    private ServerLevel rdk$level() {
        return (ServerLevel) (Object) this;
    }

    @Inject(method = "tick", at = @At("HEAD"))
    private void rdk$cause$levelTick(BooleanSupplier haveTime, CallbackInfo ci) {
        if (Causes.on) {
            Causes.levelTick(rdk$level());
        }
    }

    @Inject(method = "updatePOIOnBlockStateChange", at = @At("HEAD"))
    private void rdk$cause$changed(BlockPos pos, BlockState from, BlockState to, CallbackInfo ci) {
        if (Causes.on) {
            Causes.changed(rdk$level(), pos, from, to);
        }
    }

    @Inject(method = "tickBlock", at = @At(value = "INVOKE", target = TICK))
    private void rdk$cause$blockTick(BlockPos pos, Block type, CallbackInfo ci) {
        if (Causes.on) {
            Causes.blockTick(rdk$level(), pos, type);
        }
    }

    @Inject(method = "tickBlock", at = @At(value = "INVOKE", target = TICK, shift = At.Shift.AFTER))
    private void rdk$cause$blockTicked(BlockPos pos, Block type, CallbackInfo ci) {
        if (Causes.on) {
            Causes.blockTicked(rdk$level());
        }
    }

    @Inject(method = "tickFluid", at = @At(value = "INVOKE", target = FLUID_TICK))
    private void rdk$cause$fluidTick(BlockPos pos, Fluid type, CallbackInfo ci) {
        if (Causes.on) {
            Causes.fluidTick(rdk$level(), pos);
        }
    }

    @Inject(method = "tickFluid", at = @At(value = "INVOKE", target = FLUID_TICK, shift = At.Shift.AFTER))
    private void rdk$cause$fluidTicked(BlockPos pos, Fluid type, CallbackInfo ci) {
        if (Causes.on) {
            Causes.fluidTicked(rdk$level());
        }
    }

    @Inject(method = "blockEvent", at = @At("HEAD"))
    private void rdk$cause$eventQueued(BlockPos pos, Block block, int a, int b, CallbackInfo ci) {
        if (Causes.on) {
            Causes.eventQueued(rdk$level(), pos, block, a, b);
        }
    }

    @Inject(method = "doBlockEvent", at = @At("HEAD"))
    private void rdk$cause$eventDue(BlockEventData e, CallbackInfoReturnable<Boolean> ci) {
        if (Causes.on) {
            Causes.eventDue(rdk$level(), e);
        }
    }

    @Inject(method = "doBlockEvent", at = @At(value = "INVOKE", target = EVENT))
    private void rdk$cause$event(BlockEventData e, CallbackInfoReturnable<Boolean> ci) {
        if (Causes.on) {
            Causes.event(rdk$level(), e);
        }
    }

    @Inject(method = "doBlockEvent", at = @At(value = "INVOKE", target = EVENT, shift = At.Shift.AFTER))
    private void rdk$cause$eventRan(BlockEventData e, CallbackInfoReturnable<Boolean> ci) {
        if (Causes.on) {
            Causes.eventRan(rdk$level());
        }
    }

    @Inject(method = "addEntity", at = @At("HEAD"))
    private void rdk$cause$entityMade(Entity entity, CallbackInfoReturnable<Boolean> ci) {
        if (Causes.on) {
            Causes.entityMade(rdk$level(), entity);
        }
    }

    @Inject(method = "tickNonPassenger", at = @At("HEAD"))
    private void rdk$cause$entityTick(Entity entity, CallbackInfo ci) {
        if (Causes.on) {
            Causes.entityTick(rdk$level(), entity);
        }
    }

    @Inject(method = "tickNonPassenger", at = @At("RETURN"))
    private void rdk$cause$entityTicked(Entity entity, CallbackInfo ci) {
        if (Causes.on) {
            Causes.entityTicked(rdk$level());
        }
    }

    @Inject(method = "tickChunk", at = @At("HEAD"))
    private void rdk$cause$chunkTick(LevelChunk chunk, int speed, CallbackInfo ci) {
        if (Causes.on) {
            Causes.chunkTick(rdk$level());
        }
    }

    @Inject(method = "tickPrecipitation", at = @At("HEAD"))
    private void rdk$cause$weather(BlockPos pos, CallbackInfo ci) {
        if (Causes.on) {
            Causes.weather(rdk$level(), pos);
        }
    }

    /** Closed by the caller: Lithium leaves `tickPrecipitation` early, by a way out no hook in it sees. */
    @Inject(
        method = "tickChunk",
        at = @At(value = "INVOKE", target = "Lnet/minecraft/server/level/ServerLevel;tickPrecipitation(Lnet/minecraft/core/BlockPos;)V", shift = At.Shift.AFTER))
    private void rdk$cause$weatherDone(LevelChunk chunk, int speed, CallbackInfo ci) {
        if (Causes.on) {
            Causes.weatherDone(rdk$level());
        }
    }

    @Inject(method = "tickThunder", at = @At("HEAD"))
    private void rdk$cause$thunder(LevelChunk chunk, CallbackInfo ci) {
        if (Causes.on) {
            Causes.work(rdk$level(), BlockPos.ZERO, "thunder");
        }
    }

    @Inject(method = "tickThunder", at = @At("RETURN"))
    private void rdk$cause$thunderDone(LevelChunk chunk, CallbackInfo ci) {
        if (Causes.on) {
            Causes.worked(rdk$level());
        }
    }

    @Inject(method = "tickCustomSpawners", at = @At("HEAD"))
    private void rdk$cause$spawners(boolean enemies, CallbackInfo ci) {
        if (Causes.on) {
            Causes.work(rdk$level(), BlockPos.ZERO, "the spawners of patrols, phantoms, cats, sieges and traders");
        }
    }

    @Inject(method = "tickCustomSpawners", at = @At("RETURN"))
    private void rdk$cause$spawnersDone(boolean enemies, CallbackInfo ci) {
        if (Causes.on) {
            Causes.worked(rdk$level());
        }
    }
}

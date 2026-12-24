package rdk.causemixin;

import net.minecraft.core.BlockPos;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.world.entity.raid.Raids;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import rdk.Causes;

/** Raids belong to no block or entity, so they are recorded at the origin. */
@Mixin(Raids.class)
abstract class RaidsMixin {
    @Inject(method = "tick", at = @At("HEAD"))
    private void rdk$cause$raids(ServerLevel level, CallbackInfo ci) {
        if (Causes.on) {
            Causes.work(level, BlockPos.ZERO, "raids");
        }
    }

    @Inject(method = "tick", at = @At("RETURN"))
    private void rdk$cause$raidsDone(ServerLevel level, CallbackInfo ci) {
        if (Causes.on) {
            Causes.worked(level);
        }
    }
}

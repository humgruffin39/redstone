package rdk.causemixin;

import net.minecraft.core.BlockPos;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.world.level.dimension.end.EnderDragonFight;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import rdk.Causes;

/** The fight belongs to no block or entity, so it is recorded at the origin. */
@Mixin(EnderDragonFight.class)
abstract class DragonFightMixin {
    @Shadow private ServerLevel level;

    @Inject(method = "tick", at = @At("HEAD"))
    private void rdk$cause$dragonFight(CallbackInfo ci) {
        if (Causes.on) {
            Causes.work(level, BlockPos.ZERO, "the dragon fight");
        }
    }

    @Inject(method = "tick", at = @At("RETURN"))
    private void rdk$cause$dragonFought(CallbackInfo ci) {
        if (Causes.on) {
            Causes.worked(level);
        }
    }
}

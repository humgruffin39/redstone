package rdk.mixin;

import net.minecraft.world.TickRateManager;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.player.Player;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(TickRateManager.class)
abstract class TickRateManagerMixin {
    @Shadow
    public abstract boolean runsNormally();

    /** Otherwise what a player rides ticks for as long as the next request takes to come. */
    @Inject(method = "isEntityFrozen", at = @At("HEAD"), cancellable = true)
    private void rdk$freezeVehicles(Entity entity, CallbackInfoReturnable<Boolean> cir) {
        if (!runsNormally() && !(entity instanceof Player)) {
            cir.setReturnValue(true);
        }
    }
}

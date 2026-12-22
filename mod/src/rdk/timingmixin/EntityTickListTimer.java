package rdk.timingmixin;

import java.util.function.Consumer;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.level.entity.EntityTickList;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import rdk.Timing;

@Mixin(EntityTickList.class)
abstract class EntityTickListTimer {
    @Inject(method = "forEach", at = @At("HEAD"))
    private void rdk$time$entitiesStart(Consumer<Entity> output, CallbackInfo ci) {
        Timing.enter(Timing.ENTITIES);
    }

    @Inject(method = "forEach", at = @At("RETURN"))
    private void rdk$time$entitiesEnd(Consumer<Entity> output, CallbackInfo ci) {
        Timing.leave();
    }
}

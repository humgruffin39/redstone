package rdk.mixin;

import net.minecraft.world.level.Level;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import rdk.Rdk;

@Mixin(Level.class)
abstract class LevelMixin {
    @Inject(method = "tickBlockEntities", at = @At("HEAD"))
    private void rdk$blockEntities(CallbackInfo ci) {
        Rdk.phase("block_entity");
    }
}

package rdk.mixin;

import java.util.function.BooleanSupplier;
import net.minecraft.server.MinecraftServer;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.ModifyVariable;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import rdk.Rdk;

@Mixin(MinecraftServer.class)
abstract class MinecraftServerMixin {
    @Inject(method = "tickServer", at = @At("HEAD"))
    private void rdk$beforeTick(BooleanSupplier haveTime, CallbackInfo ci) {
        Rdk.start((MinecraftServer) (Object) this);
        Rdk.beforeTick();
    }

    @ModifyVariable(method = "tickServer", at = @At("HEAD"), argsOnly = true)
    private BooleanSupplier rdk$haveTime(BooleanSupplier haveTime) {
        return Rdk.haveTime(haveTime);
    }
}

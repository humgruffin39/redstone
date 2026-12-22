package rdk.causemixin;

import net.minecraft.server.level.ServerPlayer;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import rdk.Causes;

/** A player's own tick, which comes after every dimension's. */
@Mixin(ServerPlayer.class)
abstract class PlayerTickMixin {
    @Inject(method = "doTick", at = @At("HEAD"))
    private void rdk$cause$playerTick(CallbackInfo ci) {
        if (Causes.on) {
            Causes.work(((ServerPlayer) (Object) this).level(), ((ServerPlayer) (Object) this).blockPosition(), "a player's tick");
        }
    }

    @Inject(method = "doTick", at = @At("RETURN"))
    private void rdk$cause$playerTicked(CallbackInfo ci) {
        if (Causes.on) {
            Causes.worked(((ServerPlayer) (Object) this).level());
        }
    }
}

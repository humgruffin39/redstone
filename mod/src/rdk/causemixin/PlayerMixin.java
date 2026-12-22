package rdk.causemixin;

import net.minecraft.world.InteractionHand;
import net.minecraft.world.InteractionResult;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.phys.Vec3;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
import rdk.Causes;

/** What a player does to entities. */
@Mixin(Player.class)
abstract class PlayerMixin {
    @Inject(method = "interactOn", at = @At("HEAD"))
    private void rdk$cause$interactOn(Entity e, InteractionHand hand, Vec3 at, CallbackInfoReturnable<InteractionResult> ci) {
        if (Causes.on) {
            Causes.player(e.level(), e.blockPosition(), "clicks an entity");
        }
    }

    @Inject(method = "interactOn", at = @At("RETURN"))
    private void rdk$cause$interactedOn(Entity e, InteractionHand hand, Vec3 at, CallbackInfoReturnable<InteractionResult> ci) {
        if (Causes.on) {
            Causes.playerDone(((Entity) (Object) this).level());
        }
    }

    @Inject(method = "attack", at = @At("HEAD"))
    private void rdk$cause$attack(Entity e, CallbackInfo ci) {
        if (Causes.on) {
            Causes.player(e.level(), e.blockPosition(), "attacks an entity");
        }
    }

    @Inject(method = "attack", at = @At("RETURN"))
    private void rdk$cause$attacked(Entity e, CallbackInfo ci) {
        if (Causes.on) {
            Causes.playerDone(((Entity) (Object) this).level());
        }
    }
}

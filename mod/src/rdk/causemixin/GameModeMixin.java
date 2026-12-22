package rdk.causemixin;

import net.minecraft.core.BlockPos;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.server.level.ServerPlayer;
import net.minecraft.server.level.ServerPlayerGameMode;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.InteractionResult;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.Level;
import net.minecraft.world.phys.BlockHitResult;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
import rdk.Causes;

/** What a player does to blocks: the bench's player and a real one both come this way. */
@Mixin(ServerPlayerGameMode.class)
abstract class GameModeMixin {
    @Shadow protected ServerLevel level;

    @Inject(method = "useItemOn", at = @At("HEAD"))
    private void rdk$cause$useItemOn(
            ServerPlayer p, Level l, ItemStack item, InteractionHand hand, BlockHitResult hit, CallbackInfoReturnable<InteractionResult> ci) {
        if (Causes.on) {
            Causes.player(l, hit.getBlockPos(), "clicks");
        }
    }

    @Inject(method = "useItemOn", at = @At("RETURN"))
    private void rdk$cause$usedItemOn(
            ServerPlayer p, Level l, ItemStack item, InteractionHand hand, BlockHitResult hit, CallbackInfoReturnable<InteractionResult> ci) {
        if (Causes.on) {
            Causes.playerDone(l);
        }
    }

    @Inject(method = "useItem", at = @At("HEAD"))
    private void rdk$cause$useItem(ServerPlayer p, Level l, ItemStack item, InteractionHand hand, CallbackInfoReturnable<InteractionResult> ci) {
        if (Causes.on) {
            Causes.player(l, p.blockPosition(), "uses an item");
        }
    }

    @Inject(method = "useItem", at = @At("RETURN"))
    private void rdk$cause$usedItem(ServerPlayer p, Level l, ItemStack item, InteractionHand hand, CallbackInfoReturnable<InteractionResult> ci) {
        if (Causes.on) {
            Causes.playerDone(l);
        }
    }

    @Inject(method = "destroyBlock", at = @At("HEAD"))
    private void rdk$cause$destroyBlock(BlockPos pos, CallbackInfoReturnable<Boolean> ci) {
        if (Causes.on) {
            Causes.player(level, pos, "breaks the block");
        }
    }

    @Inject(method = "destroyBlock", at = @At("RETURN"))
    private void rdk$cause$destroyedBlock(BlockPos pos, CallbackInfoReturnable<Boolean> ci) {
        if (Causes.on) {
            Causes.playerDone(level);
        }
    }
}

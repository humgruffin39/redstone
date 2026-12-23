package rdk.causemixin;

import net.minecraft.commands.CommandSourceStack;
import net.minecraft.commands.Commands;
import net.minecraft.commands.ParseBox;
import net.minecraft.core.BlockPos;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import rdk.Causes;

@Mixin(Commands.class)
abstract class CommandsMixin {
    @Inject(method = "performCommand", at = @At("HEAD"))
    private static void rdk$cause$command(CommandSourceStack source, ParseBox.Result parsed, String text, CallbackInfo ci) {
        if (Causes.on) {
            Causes.command(BlockPos.containing(source.getPosition()), "/" + text);
        }
    }

    @Inject(method = "performCommand", at = @At("RETURN"))
    private static void rdk$cause$commandDone(CommandSourceStack source, ParseBox.Result parsed, String text, CallbackInfo ci) {
        if (Causes.on) {
            Causes.commandDone();
        }
    }
}

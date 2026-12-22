package rdk.causemixin;

import com.mojang.brigadier.ParseResults;
import net.minecraft.commands.CommandSourceStack;
import net.minecraft.commands.Commands;
import net.minecraft.core.BlockPos;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import rdk.Causes;

@Mixin(Commands.class)
abstract class CommandsMixin {
    @Inject(method = "performCommand", at = @At("HEAD"))
    private void rdk$cause$command(ParseResults<CommandSourceStack> parsed, String text, CallbackInfo ci) {
        if (Causes.on) {
            Causes.command(BlockPos.containing(parsed.getContext().getSource().getPosition()), "/" + text);
        }
    }

    @Inject(method = "performCommand", at = @At("RETURN"))
    private void rdk$cause$commandDone(ParseResults<CommandSourceStack> parsed, String text, CallbackInfo ci) {
        if (Causes.on) {
            Causes.commandDone();
        }
    }
}

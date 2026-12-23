package rdk.causemixin;

import net.minecraft.commands.CommandSourceStack;
import net.minecraft.commands.functions.CommandFunction;
import net.minecraft.core.BlockPos;
import net.minecraft.server.ServerFunctionManager;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import rdk.Causes;

@Mixin(ServerFunctionManager.class)
abstract class FunctionsMixin {
    @Inject(method = "execute", at = @At("HEAD"))
    private static void rdk$cause$function(CommandFunction<CommandSourceStack> f, CommandSourceStack source, CallbackInfo ci) {
        if (Causes.on) {
            Causes.command(BlockPos.containing(source.getPosition()), "function " + f.id());
        }
    }

    @Inject(method = "execute", at = @At("RETURN"))
    private static void rdk$cause$functionDone(CommandFunction<CommandSourceStack> f, CommandSourceStack source, CallbackInfo ci) {
        if (Causes.on) {
            Causes.commandDone();
        }
    }
}

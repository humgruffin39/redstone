package rdk.mixin;

import net.minecraft.server.level.ChunkMap;
import net.minecraft.util.Util;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Redirect;
import rdk.Rdk;

/** Counts the time between two saves of a chunk in ticks. Moonrise saves chunks in its own way. */
@Mixin(ChunkMap.class)
abstract class ChunkMapMixin {
    @Redirect(
        method = {"saveChunksEagerly", "saveAllChunks"},
        at = @At(value = "INVOKE", target = "Lnet/minecraft/util/Util;getMillis()J"),
        require = 0
    )
    private long rdk$millis() {
        return Rdk.millis(Util.getMillis());
    }
}

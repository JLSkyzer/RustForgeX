package dev.rustforgex.commit;

import java.util.function.IntFunction;
import net.minecraft.core.BlockPos;
import net.minecraft.server.MinecraftServer;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.chunk.LevelChunk;
import net.minecraft.world.ticks.TickPriority;

/**
 * Le monde d'un serveur, vu par les applicateurs.
 *
 * <p>Composant : C-22. Décision : ADR-097. Maturité : {@code EXPERIMENTAL}.
 * <strong>Exécuté dans le seul monde jetable des GameTests</strong> : appliquer des
 * commandes à une partie attend un accord explicite (ADR-073, ADR-097).
 */
public final class ServerLevelPort implements WorldPort {

    private final MinecraftServer server;
    private final IntFunction<ServerLevel> levels;

    /**
     * @param server le serveur dont le fil est autoritatif
     * @param levels la dimension d'un indice de la partie, ou {@code null}
     */
    public ServerLevelPort(MinecraftServer server, IntFunction<ServerLevel> levels) {
        this.server = server;
        this.levels = levels;
    }

    @Override
    public boolean onAuthoritativeThread() {
        return server.isSameThread();
    }

    @Override
    public boolean isChunkLoaded(int dimension, int chunkX, int chunkZ) {
        ServerLevel level = levels.apply(dimension);
        // getChunkNow ne charge ni ne génère : un chunk absent rend null (R-471).
        return level != null && level.getChunkSource().getChunkNow(chunkX, chunkZ) != null;
    }

    @Override
    public boolean isInWorld(int dimension, int x, int y, int z) {
        ServerLevel level = levels.apply(dimension);
        return level != null && level.isInWorldBounds(new BlockPos(x, y, z));
    }

    @Override
    public boolean isKnownState(int stateId) {
        return Block.BLOCK_STATE_REGISTRY.byId(stateId) != null;
    }

    @Override
    public void setBlock(int dimension, int x, int y, int z, int stateId, int flags) {
        BlockState state = Block.BLOCK_STATE_REGISTRY.byId(stateId);
        levels.apply(dimension).setBlock(new BlockPos(x, y, z), state, flags);
    }

    @Override
    public void scheduleTick(int dimension, int x, int y, int z, int delay, int priority) {
        ServerLevel level = levels.apply(dimension);
        BlockPos position = new BlockPos(x, y, z);
        level.scheduleTick(position, level.getBlockState(position).getBlock(), delay,
                TickPriority.byValue(priority));
    }

    @Override
    public void markChunkDirty(int dimension, int chunkX, int chunkZ) {
        LevelChunk chunk = levels.apply(dimension).getChunkSource().getChunkNow(chunkX, chunkZ);
        if (chunk != null) {
            chunk.setUnsaved(true);
        }
    }
}

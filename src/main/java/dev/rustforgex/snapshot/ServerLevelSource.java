package dev.rustforgex.snapshot;

import net.minecraft.core.BlockPos;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.Mob;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.chunk.LevelChunk;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.Vec3;

/**
 * Une dimension d'un serveur, vue par les captures. Lecture seule : rien n'est écrit, aucun
 * chunk n'est chargé.
 *
 * <p>Composant : C-19. Décision : ADR-099. Maturité : {@code EXPERIMENTAL}. Appelée par
 * personne en jeu.
 *
 * <p>Une instance sert le fil du serveur seul : elle réemploie une position mutable.
 */
public final class ServerLevelSource implements BlockSource, EntitySource {

    private final ServerLevel level;
    private final BlockPos.MutableBlockPos position = new BlockPos.MutableBlockPos();

    /** @param level la dimension lue */
    public ServerLevelSource(ServerLevel level) {
        this.level = level;
    }

    @Override
    public boolean onOwnerThread() {
        return level.getServer().isSameThread();
    }

    @Override
    public int minBuildHeight() {
        return level.getMinBuildHeight();
    }

    @Override
    public int maxBuildHeight() {
        return level.getMaxBuildHeight();
    }

    @Override
    public boolean isChunkLoaded(int chunkX, int chunkZ) {
        // getChunkNow ne charge ni ne génère : un chunk absent rend null (FM-27).
        return level.getChunkSource().getChunkNow(chunkX, chunkZ) != null;
    }

    @Override
    public int stateIdAt(int x, int y, int z) {
        LevelChunk chunk = level.getChunkSource().getChunkNow(x >> 4, z >> 4);
        return Block.getId(chunk.getBlockState(position.set(x, y, z)));
    }

    @Override
    public boolean isPresent(int entityId) {
        return level.getEntity(entityId) != null;
    }

    @Override
    public boolean read(int entityId, EntityRow row) {
        Entity entity = level.getEntity(entityId);
        if (entity == null || entity.isRemoved()) {
            return false;
        }
        Vec3 velocity = entity.getDeltaMovement();
        AABB box = entity.getBoundingBox();
        row.x = entity.getX();
        row.y = entity.getY();
        row.z = entity.getZ();
        row.velocityX = velocity.x;
        row.velocityY = velocity.y;
        row.velocityZ = velocity.z;
        row.minX = box.minX;
        row.minY = box.minY;
        row.minZ = box.minZ;
        row.maxX = box.maxX;
        row.maxY = box.maxY;
        row.maxZ = box.maxZ;
        int flags = 0;
        if (entity.onGround()) {
            flags |= EntityRow.ON_GROUND;
        }
        if (entity.isInWater()) {
            flags |= EntityRow.IN_WATER;
        }
        if (entity.isAlive()) {
            flags |= EntityRow.ALIVE;
        }
        row.target = -1;
        if (entity instanceof Mob mob) {
            flags |= EntityRow.MOB;
            LivingEntity target = mob.getTarget();
            if (target != null) {
                row.target = target.getId();
            }
        }
        row.flags = flags;
        return true;
    }
}

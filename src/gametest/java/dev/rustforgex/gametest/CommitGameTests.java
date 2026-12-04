package dev.rustforgex.gametest;

import dev.rustforgex.commit.BufferApplier;
import dev.rustforgex.commit.BufferApplier.Outcome;
import dev.rustforgex.commit.GameCommand;
import dev.rustforgex.commit.ServerLevelPort;
import java.util.ArrayList;
import java.util.List;
import net.minecraft.core.BlockPos;
import net.minecraft.gametest.framework.GameTest;
import net.minecraft.gametest.framework.GameTestHelper;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.chunk.LevelChunk;
import net.minecraftforge.gametest.GameTestHolder;
import net.minecraftforge.gametest.PrefixGameTestTemplate;

/**
 * C-22 contre un monde réel, <strong>jetable</strong> : celui du serveur de GameTests du
 * dépôt. Autorisé par Killian le 2026-12-04 pour ce monde seulement (ADR-097) ; ces
 * classes ne sont dans aucun artefact.
 */
@GameTestHolder("rustforgex")
@PrefixGameTestTemplate(false)
public final class CommitGameTests {

    private static final int OVERWORLD = 0;

    /** Un chunk que rien n'a de raison d'avoir chargé. */
    private static final int FAR_CHUNK = 20_000;

    private CommitGameTests() {
    }

    @GameTest(template = "empty", timeoutTicks = 600)
    public static void worldCommandsReachTheTestWorld(GameTestHelper helper) {
        ServerLevel level = helper.getLevel();
        BlockPos position = helper.absolutePos(new BlockPos(2, 2, 2));
        ChunkPos centre = new ChunkPos(position);
        // Un bloc posé exige ses huit chunks voisins : ils sont tenus le temps du test.
        force(level, centre, true);
        helper.succeedWhen(() -> {
            for (int dx = -1; dx <= 1; dx++) {
                for (int dz = -1; dz <= 1; dz++) {
                    helper.assertTrue(
                            level.getChunkSource().getChunkNow(centre.x + dx, centre.z + dz)
                                    != null,
                            "voisinage pas encore chargé");
                }
            }
            check(helper, level, position, centre);
            force(level, centre, false);
        });
    }

    private static void check(
            GameTestHelper helper, ServerLevel level, BlockPos position, ChunkPos centre) {
        List<Throwable> faults = new ArrayList<>();
        BufferApplier applier = BufferApplier.forWorld(
                new ServerLevelPort(level.getServer(),
                        dimension -> dimension == OVERWORLD ? level : null),
                faults::add);

        BlockState stone = Blocks.STONE.defaultBlockState();
        expect(helper, Outcome.APPLIED, applier.apply(List.of(new GameCommand.SetBlock(
                OVERWORLD, position.getX(), position.getY(), position.getZ(),
                Block.getId(stone), Block.UPDATE_ALL))));
        helper.assertTrue(level.getBlockState(position) == stone, "bloc non posé");

        expect(helper, Outcome.APPLIED, applier.apply(List.of(new GameCommand.ScheduleTick(
                OVERWORLD, position.getX(), position.getY(), position.getZ(), 200, 0))));
        helper.assertTrue(level.getBlockTicks().hasScheduledTick(position, Blocks.STONE),
                "mise à jour non programmée");

        LevelChunk chunk = level.getChunk(centre.x, centre.z);
        chunk.setUnsaved(false);
        expect(helper, Outcome.APPLIED, applier.apply(List.of(
                new GameCommand.MarkChunkDirty(OVERWORLD, centre.x, centre.z))));
        helper.assertTrue(chunk.isUnsaved(), "chunk non marqué");

        // T-315, R-471 : un chunk absent fait refuser, et reste absent.
        int loaded = level.getChunkSource().getLoadedChunksCount();
        expect(helper, Outcome.INVALID, applier.apply(List.of(new GameCommand.SetBlock(
                OVERWORLD, FAR_CHUNK << 4, position.getY(), 0, Block.getId(stone),
                Block.UPDATE_ALL))));
        expect(helper, Outcome.INVALID, applier.apply(List.of(
                new GameCommand.MarkChunkDirty(OVERWORLD, FAR_CHUNK, 0))));
        helper.assertTrue(level.getChunkSource().getChunkNow(FAR_CHUNK, 0) == null,
                "le chunk lointain a été chargé");
        helper.assertTrue(level.getChunkSource().getLoadedChunksCount() == loaded,
                "un chunk a été chargé");

        expect(helper, Outcome.INVALID, applier.apply(List.of(new GameCommand.SetBlock(
                OVERWORLD, position.getX(), position.getY(), position.getZ(), -1, 3))));
        helper.assertTrue(level.getBlockState(position) == stone, "bloc changé par un refus");
        helper.assertTrue(faults.isEmpty(), "un applicateur a levé : " + faults);
    }

    private static void expect(GameTestHelper helper, Outcome wanted, Outcome got) {
        helper.assertTrue(wanted == got, "attendu " + wanted + ", obtenu " + got);
    }

    private static void force(ServerLevel level, ChunkPos centre, boolean forced) {
        for (int dx = -1; dx <= 1; dx++) {
            for (int dz = -1; dz <= 1; dz++) {
                level.setChunkForced(centre.x + dx, centre.z + dz, forced);
            }
        }
    }
}

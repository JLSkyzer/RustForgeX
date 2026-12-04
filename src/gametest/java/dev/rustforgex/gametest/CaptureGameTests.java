package dev.rustforgex.gametest;

import com.mojang.logging.LogUtils;
import dev.rustforgex.snapshot.BlockBox;
import dev.rustforgex.snapshot.BlockRegionCapture;
import dev.rustforgex.snapshot.CaptureStatus;
import dev.rustforgex.snapshot.EntityRow;
import dev.rustforgex.snapshot.EntitySetCapture;
import dev.rustforgex.snapshot.ServerLevelSource;
import java.lang.management.ManagementFactory;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import net.minecraft.core.BlockPos;
import net.minecraft.gametest.framework.GameTest;
import net.minecraft.gametest.framework.GameTestHelper;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.world.entity.EntityType;
import net.minecraft.world.entity.animal.Pig;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraftforge.gametest.GameTestHolder;
import net.minecraftforge.gametest.PrefixGameTestTemplate;
import org.slf4j.Logger;

/**
 * C-19 contre un monde réel, jetable : celui du serveur de GameTests du dépôt (ADR-097,
 * ADR-099). Les captures ne font que lire ; ces classes ne sont dans aucun artefact.
 */
@GameTestHolder("rustforgex")
@PrefixGameTestTemplate(false)
public final class CaptureGameTests {

    private static final Logger LOGGER = LogUtils.getLogger();

    /** Un chunk que rien n'a de raison d'avoir chargé. */
    private static final int FAR_CHUNK = 30_000;

    private CaptureGameTests() {
    }

    @GameTest(template = "empty", timeoutTicks = 600)
    public static void capturesReadTheTestWorldAndLoadNothing(GameTestHelper helper) {
        ServerLevel level = helper.getLevel();
        BlockPos corner = helper.absolutePos(new BlockPos(0, 1, 0));
        level.setBlock(corner, Blocks.STONE.defaultBlockState(), Block.UPDATE_CLIENTS);
        level.setBlock(corner.offset(2, 1, 1), Blocks.OAK_PLANKS.defaultBlockState(),
                Block.UPDATE_CLIENTS);
        Pig pig = helper.spawnWithNoFreeWill(EntityType.PIG, new BlockPos(1, 2, 1));
        helper.runAfterDelay(5, () -> {
            blocks(helper, level, corner);
            entities(helper, level, pig);
            helper.succeed();
        });
    }

    private static void blocks(GameTestHelper helper, ServerLevel level, BlockPos corner) {
        ServerLevelSource source = new ServerLevelSource(level);
        BlockRegionCapture capture = new BlockRegionCapture();
        BlockBox box = new BlockBox(corner.getX(), corner.getY(), corner.getZ(), 3, 2, 2);
        ByteBuffer data = buffer(BlockRegionCapture.MAX_BYTES);

        expect(helper, CaptureStatus.OK, capture.capture(source, 0, box, data));

        int palette = data.getInt(24);
        int cell = 0;
        for (int y = 0; y < box.sizeY(); y++) {
            for (int z = 0; z < box.sizeZ(); z++) {
                for (int x = 0; x < box.sizeX(); x++) {
                    int index = data.getShort(28 + 4 * palette + 2 * cell++) & 0xffff;
                    int expected = Block.getId(level.getBlockState(corner.offset(x, y, z)));
                    helper.assertTrue(data.getInt(28 + 4 * index) == expected,
                            "bloc différent en " + x + " " + y + " " + z);
                }
            }
        }
        helper.assertTrue(palette >= 3, "air, pierre et planches attendus : " + palette);

        // T-284 : un chunk absent fait refuser, et reste absent.
        int loaded = level.getChunkSource().getLoadedChunksCount();
        int position = data.position();
        expect(helper, CaptureStatus.REGION_NOT_LOADED, capture.capture(source, 0,
                new BlockBox(FAR_CHUNK << 4, corner.getY(), 0, 4, 4, 4), data));
        helper.assertTrue(data.position() == position, "un refus a avancé le tampon");
        helper.assertTrue(level.getChunkSource().getChunkNow(FAR_CHUNK, 0) == null,
                "le chunk lointain a été chargé");
        helper.assertTrue(level.getChunkSource().getLoadedChunksCount() == loaded,
                "un chunk a été chargé");

        BlockBox column = new BlockBox(corner.getX(), corner.getY(), corner.getZ(), 3, 16, 3);
        data.clear();
        // Sans ce contrôle, des captures refusées n'alloueraient rien et passeraient pour sobres.
        expect(helper, CaptureStatus.OK, capture.capture(source, 0, column, data));
        LOGGER.info("GameTest C-19 : {} octets alloués pour 1 000 captures de blocs {}x{}x{}",
                allocated(capture, source, column, data),
                column.sizeX(), column.sizeY(), column.sizeZ());
    }

    /** Observation, sans assertion : ce que la lecture du vrai monde alloue sur ce fil. */
    private static long allocated(BlockRegionCapture capture, ServerLevelSource source,
            BlockBox box, ByteBuffer data) {
        com.sun.management.ThreadMXBean threads =
                (com.sun.management.ThreadMXBean) ManagementFactory.getThreadMXBean();
        long thread = Thread.currentThread().getId();
        for (int i = 0; i < 200; i++) {
            data.clear();
            capture.capture(source, 0, box, data);
        }
        long before = threads.getThreadAllocatedBytes(thread);
        for (int i = 0; i < 1000; i++) {
            data.clear();
            capture.capture(source, 0, box, data);
        }
        return threads.getThreadAllocatedBytes(thread) - before;
    }

    private static void entities(GameTestHelper helper, ServerLevel level, Pig pig) {
        ServerLevelSource source = new ServerLevelSource(level);
        EntitySetCapture capture = new EntitySetCapture();
        ByteBuffer data = buffer(1024);

        expect(helper, CaptureStatus.OK,
                capture.capture(source, 0, new int[] {pig.getId()}, data));

        helper.assertTrue(data.getInt(12) == 1, "le cochon manque");
        helper.assertTrue(data.getInt(16) == pig.getId(), "mauvais identifiant");
        helper.assertTrue(data.getDouble(20) == pig.getX(), "x différent");
        helper.assertTrue(data.getDouble(28) == pig.getY(), "y différent");
        helper.assertTrue(data.getDouble(36) == pig.getZ(), "z différent");
        int flags = data.getInt(20 + 12 * 8);
        helper.assertTrue((flags & (EntityRow.ALIVE | EntityRow.MOB))
                == (EntityRow.ALIVE | EntityRow.MOB), "drapeaux : " + flags);
        helper.assertTrue(data.getInt(20 + 12 * 8 + 4) == -1, "cible inattendue");

        int position = data.position();
        expect(helper, CaptureStatus.REGION_NOT_LOADED,
                capture.capture(source, 0, new int[] {Integer.MAX_VALUE}, data));
        pig.discard();
        expect(helper, CaptureStatus.REGION_NOT_LOADED,
                capture.capture(source, 0, new int[] {pig.getId()}, data));
        helper.assertTrue(data.position() == position, "un refus a avancé le tampon");
    }

    private static ByteBuffer buffer(int capacity) {
        return ByteBuffer.allocateDirect(capacity).order(ByteOrder.LITTLE_ENDIAN);
    }

    private static void expect(GameTestHelper helper, CaptureStatus wanted, CaptureStatus got) {
        helper.assertTrue(wanted == got, "attendu " + wanted + ", obtenu " + got);
    }
}

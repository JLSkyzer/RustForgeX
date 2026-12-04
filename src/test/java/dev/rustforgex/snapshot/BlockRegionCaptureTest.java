package dev.rustforgex.snapshot;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.lang.management.ManagementFactory;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Map;
import java.util.Set;
import org.junit.jupiter.api.DisplayName;
import org.junit.jupiter.api.Test;

/** C-19, capture d'une région de blocs, contre un monde factice. T-280 à T-282, T-284. */
class BlockRegionCaptureTest {

    private static final int DIMENSION = 3;

    /** Un monde fait d'états posés à la main ; lire un chunk absent est un défaut. */
    private static final class FakeBlocks implements BlockSource {
        final Map<String, Integer> states = new HashMap<>();
        final Set<Long> absent = new HashSet<>();
        boolean owner = true;
        int reads;
        /** Quand il vaut vrai, chaque position a son propre état. */
        boolean distinct;

        @Override
        public boolean onOwnerThread() {
            return owner;
        }

        @Override
        public int minBuildHeight() {
            return -64;
        }

        @Override
        public int maxBuildHeight() {
            return 320;
        }

        @Override
        public boolean isChunkLoaded(int chunkX, int chunkZ) {
            return absent.isEmpty() || !absent.contains(key(chunkX, chunkZ));
        }

        @Override
        public int stateIdAt(int x, int y, int z) {
            if (!absent.isEmpty() && absent.contains(key(x >> 4, z >> 4))) {
                throw new AssertionError("lecture d'un chunk absent");
            }
            reads++;
            if (distinct) {
                return reads;
            }
            if (states.isEmpty()) {
                return 0;
            }
            return states.getOrDefault(x + " " + y + " " + z, 0);
        }

        static long key(int chunkX, int chunkZ) {
            return ((long) chunkX << 32) ^ (chunkZ & 0xffff_ffffL);
        }
    }

    private static ByteBuffer buffer(int capacity) {
        return ByteBuffer.allocateDirect(capacity).order(ByteOrder.LITTLE_ENDIAN);
    }

    /** Les états décodés, dans l'ordre y, z, x. */
    private static int[] decode(ByteBuffer data, int start) {
        int cells = (data.get(start + 20) & 0xff) * (data.get(start + 21) & 0xff)
                * (data.get(start + 22) & 0xff);
        int palette = data.getInt(start + 24);
        int indices = start + 28 + 4 * palette;
        int[] states = new int[cells];
        for (int i = 0; i < cells; i++) {
            int index = data.getShort(indices + 2 * i) & 0xffff;
            assertTrue(index < palette, "indice hors palette");
            states[i] = data.getInt(start + 28 + 4 * index);
        }
        return states;
    }

    @Test
    @DisplayName("T-280 : la capture porte l'état au moment de la prise, et ne change plus")
    void captureEqualsTheStateAtCapture() {
        FakeBlocks world = new FakeBlocks();
        world.states.put("15 10 -1", 7);
        world.states.put("16 10 -1", 8);
        world.states.put("16 11 0", 9);
        BlockBox box = new BlockBox(15, 10, -1, 2, 2, 2);
        ByteBuffer data = buffer(1024);

        assertEquals(CaptureStatus.OK,
                new BlockRegionCapture().capture(world, DIMENSION, box, data));

        world.states.put("15 10 -1", 99);
        assertEquals(1, data.getShort(0), "schéma");
        assertEquals(2, data.getShort(2), "type");
        assertEquals(DIMENSION, data.getInt(4));
        assertEquals(15, data.getInt(8));
        assertEquals(10, data.getInt(12));
        assertEquals(-1, data.getInt(16));
        assertEquals(4, data.getInt(24), "palette : 7, 8, 0 et 9");
        assertEquals(28 + 4 * 4 + 8 * 2, data.position());
        // Ordre y, z, x : le voisin en x suit, pas le voisin en z.
        assertArrayEquals(new int[] {7, 8, 0, 0, 0, 0, 0, 9}, decode(data, 0));
    }

    @Test
    @DisplayName("les captures se suivent dans le même tampon sans se mêler")
    void capturesFollowEachOtherInOneBuffer() {
        FakeBlocks world = new FakeBlocks();
        world.states.put("0 0 0", 5);
        world.states.put("1 0 0", 6);
        BlockRegionCapture capture = new BlockRegionCapture();
        ByteBuffer data = buffer(1024);

        capture.capture(world, DIMENSION, new BlockBox(0, 0, 0, 1, 1, 1), data);
        int second = data.position();
        capture.capture(world, DIMENSION, new BlockBox(1, 0, 0, 1, 1, 1), data);

        assertArrayEquals(new int[] {5}, decode(data, 0));
        assertArrayEquals(new int[] {6}, decode(data, second));
        assertEquals(1, data.getInt(second + 24), "la palette repart de zéro");
    }

    @Test
    @DisplayName("T-281 : un tampon trop court fait refuser sans rien écrire")
    void aShortBufferIsRefusedAndNothingIsWritten() {
        FakeBlocks world = new FakeBlocks();
        BlockBox box = new BlockBox(0, 0, 0, 4, 4, 4);
        ByteBuffer tooSmallForAnything = buffer(40);
        assertEquals(CaptureStatus.BUDGET_EXCEEDED,
                new BlockRegionCapture().capture(world, DIMENSION, box, tooSmallForAnything));
        assertEquals(0, world.reads, "refus avant toute lecture");

        // Assez pour les indices et un état, pas pour la palette réelle.
        world.distinct = true;
        ByteBuffer data = buffer(28 + 4 + 64 * 2);
        assertEquals(CaptureStatus.BUDGET_EXCEEDED,
                new BlockRegionCapture().capture(world, DIMENSION, box, data));
        assertEquals(0, data.position());
        assertEquals(0, data.getLong(0), "rien d'écrit");
    }

    @Test
    @DisplayName("T-284 : un chunk absent fait refuser avant toute lecture")
    void anUnloadedChunkIsRefusedBeforeAnyRead() {
        FakeBlocks world = new FakeBlocks();
        world.absent.add(FakeBlocks.key(1, 0));
        ByteBuffer data = buffer(1024);

        assertEquals(CaptureStatus.REGION_NOT_LOADED, new BlockRegionCapture()
                .capture(world, DIMENSION, new BlockBox(14, 0, 0, 4, 1, 1), data));

        assertEquals(0, world.reads);
        assertEquals(0, data.position());
    }

    @Test
    @DisplayName("hors du fil propriétaire, rien n'est lu")
    void offTheOwnerThreadNothingIsRead() {
        FakeBlocks world = new FakeBlocks();
        world.owner = false;
        assertEquals(CaptureStatus.OFF_THREAD, new BlockRegionCapture()
                .capture(world, DIMENSION, new BlockBox(0, 0, 0, 1, 1, 1), buffer(64)));
        assertEquals(0, world.reads);
    }

    @Test
    @DisplayName("une boîte vide, trop grande ou hors du monde est refusée")
    void badBoxesAreRefused() {
        FakeBlocks world = new FakeBlocks();
        BlockRegionCapture capture = new BlockRegionCapture();
        ByteBuffer data = buffer(BlockRegionCapture.MAX_BYTES);
        assertEquals(CaptureStatus.UNBOUNDED_REGION,
                capture.capture(world, 0, new BlockBox(0, 0, 0, 0, 1, 1), data));
        assertEquals(CaptureStatus.TOO_LARGE,
                capture.capture(world, 0, new BlockBox(0, 0, 0, 33, 1, 1), data));
        assertEquals(CaptureStatus.TOO_LARGE,
                capture.capture(world, 0, new BlockBox(0, 0, 0, 1, 1, 33), data));
        assertEquals(CaptureStatus.OUT_OF_WORLD,
                capture.capture(world, 0, new BlockBox(0, -65, 0, 1, 1, 1), data));
        assertEquals(CaptureStatus.OUT_OF_WORLD,
                capture.capture(world, 0, new BlockBox(0, 319, 0, 1, 2, 1), data));
        assertEquals(CaptureStatus.OUT_OF_WORLD, capture.capture(
                world, 0, new BlockBox(Integer.MAX_VALUE, 0, 0, 2, 1, 1), data));
        assertEquals(0, world.reads);
        assertEquals(CaptureStatus.OK,
                capture.capture(world, 0, new BlockBox(0, 319, 0, 32, 1, 32), data));
    }

    @Test
    @DisplayName("au-delà de 128 Kio la capture est refusée, même si le tampon le contient")
    void thePayloadIsCappedAt128KiB() {
        FakeBlocks world = new FakeBlocks();
        world.distinct = true;
        ByteBuffer data = buffer(4 * BlockRegionCapture.MAX_BYTES);

        assertEquals(CaptureStatus.TOO_LARGE, new BlockRegionCapture()
                .capture(world, 0, new BlockBox(0, 0, 0, 32, 32, 32), data));

        assertEquals(0, data.position());
    }

    @Test
    @DisplayName("T-282 : en régime établi la capture n'alloue pas sur le tas Java")
    void aSteadyCaptureDoesNotAllocate() {
        FakeBlocks world = new FakeBlocks();
        BlockRegionCapture capture = new BlockRegionCapture();
        BlockBox box = new BlockBox(0, 0, 0, 16, 16, 16);
        ByteBuffer data = buffer(BlockRegionCapture.MAX_BYTES);
        com.sun.management.ThreadMXBean threads =
                (com.sun.management.ThreadMXBean) ManagementFactory.getThreadMXBean();
        long thread = Thread.currentThread().getId();
        for (int i = 0; i < 200; i++) {
            data.clear();
            capture.capture(world, 0, box, data);
        }

        long before = threads.getThreadAllocatedBytes(thread);
        for (int i = 0; i < 1000; i++) {
            data.clear();
            capture.capture(world, 0, box, data);
        }
        long allocated = threads.getThreadAllocatedBytes(thread) - before;

        assertTrue(allocated < 1000, "octets alloués pour 1 000 captures : " + allocated);
    }
}

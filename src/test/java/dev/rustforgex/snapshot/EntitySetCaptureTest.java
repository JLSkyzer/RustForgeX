package dev.rustforgex.snapshot;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.lang.management.ManagementFactory;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import org.junit.jupiter.api.DisplayName;
import org.junit.jupiter.api.Test;

/** C-19, capture d'un ensemble d'entités, contre un monde factice. T-280 à T-282, FM-26. */
class EntitySetCaptureTest {

    /** Des entités d'identifiant 0 à count - 1, dont les valeurs suivent l'identifiant. */
    private static final class FakeEntities implements EntitySource {
        int count = 4;
        int removed = -1;
        double shift;
        boolean owner = true;
        int reads;

        @Override
        public boolean onOwnerThread() {
            return owner;
        }

        @Override
        public boolean isPresent(int entityId) {
            return entityId >= 0 && entityId < count;
        }

        @Override
        public boolean read(int entityId, EntityRow row) {
            reads++;
            if (entityId == removed || !isPresent(entityId)) {
                return false;
            }
            row.x = entityId + 0.25 + shift;
            row.y = entityId + 0.5;
            row.z = entityId + 0.75;
            row.velocityX = -entityId;
            row.velocityY = 1;
            row.velocityZ = 2;
            row.minX = entityId;
            row.minY = entityId + 1;
            row.minZ = entityId + 2;
            row.maxX = entityId + 3;
            row.maxY = entityId + 4;
            row.maxZ = entityId + 5;
            row.flags = EntityRow.ON_GROUND | EntityRow.ALIVE;
            row.target = entityId + 100;
            return true;
        }
    }

    private static ByteBuffer buffer(int capacity) {
        return ByteBuffer.allocateDirect(capacity).order(ByteOrder.LITTLE_ENDIAN);
    }

    /** Décalage de la colonne {@code column} (0 : x … 11 : maxZ) pour {@code n} demandées. */
    private static int doubles(int n, int column) {
        return 16 + 4 * n + 8 * n * column;
    }

    @Test
    @DisplayName("T-280 : chaque colonne porte les valeurs au moment de la prise")
    void columnsEqualTheStateAtCapture() {
        FakeEntities world = new FakeEntities();
        ByteBuffer data = buffer(1024);

        assertEquals(CaptureStatus.OK,
                new EntitySetCapture().capture(world, 5, new int[] {3, 1}, data));
        world.shift = 1000;

        assertEquals(16 + 2 * EntitySetCapture.BYTES_PER_ENTITY, data.position());
        assertEquals(1, data.getShort(0), "schéma");
        assertEquals(1, data.getShort(2), "type");
        assertEquals(5, data.getInt(4));
        assertEquals(2, data.getInt(8), "demandées");
        assertEquals(2, data.getInt(12), "présentes");
        assertEquals(3, data.getInt(16));
        assertEquals(1, data.getInt(20));
        double[] first = {3.25, 3.5, 3.75, -3, 1, 2, 3, 4, 5, 6, 7, 8};
        double[] second = {1.25, 1.5, 1.75, -1, 1, 2, 1, 2, 3, 4, 5, 6};
        for (int column = 0; column < first.length; column++) {
            assertEquals(first[column], data.getDouble(doubles(2, column)), "colonne " + column);
            assertEquals(second[column], data.getDouble(doubles(2, column) + 8),
                    "colonne " + column);
        }
        int flags = doubles(2, 12);
        assertEquals(EntityRow.ON_GROUND | EntityRow.ALIVE, data.getInt(flags));
        assertEquals(103, data.getInt(flags + 8));
        assertEquals(101, data.getInt(flags + 12));
    }

    @Test
    @DisplayName("FM-26 : une entité retirée pendant la copie est exclue, la place reste nulle")
    void anEntityRemovedDuringTheCopyIsExcluded() {
        FakeEntities world = new FakeEntities();
        world.removed = 1;
        ByteBuffer data = buffer(1024);
        for (int i = 0; i < data.capacity(); i++) {
            data.put(i, (byte) 0x7f);
        }

        assertEquals(CaptureStatus.OK,
                new EntitySetCapture().capture(world, 0, new int[] {0, 1, 2}, data));

        assertEquals(3, data.getInt(8));
        assertEquals(2, data.getInt(12));
        assertEquals(0, data.getInt(16));
        assertEquals(2, data.getInt(20));
        assertEquals(0, data.getInt(24), "la place restante est nulle");
        assertEquals(0.0, data.getDouble(doubles(3, 0) + 16));
        assertEquals(0, data.getInt(doubles(3, 12) + 8));
        assertEquals(0, data.getInt(doubles(3, 12) + 12 + 8));
    }

    @Test
    @DisplayName("T-284 : une entité introuvable au départ fait refuser tout")
    void anUnknownEntityRefusesTheWholeSet() {
        FakeEntities world = new FakeEntities();
        ByteBuffer data = buffer(1024);

        assertEquals(CaptureStatus.REGION_NOT_LOADED,
                new EntitySetCapture().capture(world, 0, new int[] {0, 9}, data));

        assertEquals(0, world.reads);
        assertEquals(0, data.position());
    }

    @Test
    @DisplayName("T-281 : ni ensemble vide, ni tampon trop court, ni autre fil")
    void emptyShortOrOffThreadAreRefused() {
        FakeEntities world = new FakeEntities();
        EntitySetCapture capture = new EntitySetCapture();
        assertEquals(CaptureStatus.UNBOUNDED_REGION,
                capture.capture(world, 0, new int[0], buffer(64)));
        ByteBuffer exact = buffer(16 + EntitySetCapture.BYTES_PER_ENTITY);
        ByteBuffer short1 = buffer(16 + EntitySetCapture.BYTES_PER_ENTITY - 1);
        assertEquals(CaptureStatus.BUDGET_EXCEEDED,
                capture.capture(world, 0, new int[] {0}, short1));
        assertEquals(0, short1.position());
        world.owner = false;
        assertEquals(CaptureStatus.OFF_THREAD, capture.capture(world, 0, new int[] {0}, exact));
        assertEquals(0, world.reads);
        world.owner = true;
        assertEquals(CaptureStatus.OK, capture.capture(world, 0, new int[] {0}, exact));
    }

    @Test
    @DisplayName("T-282 : en régime établi la capture n'alloue pas sur le tas Java")
    void aSteadyCaptureDoesNotAllocate() {
        FakeEntities world = new FakeEntities();
        world.count = 2000;
        int[] ids = new int[2000];
        for (int i = 0; i < ids.length; i++) {
            ids[i] = i;
        }
        EntitySetCapture capture = new EntitySetCapture();
        ByteBuffer data = buffer(16 + ids.length * EntitySetCapture.BYTES_PER_ENTITY);
        com.sun.management.ThreadMXBean threads =
                (com.sun.management.ThreadMXBean) ManagementFactory.getThreadMXBean();
        long thread = Thread.currentThread().getId();
        for (int i = 0; i < 200; i++) {
            data.clear();
            capture.capture(world, 0, ids, data);
        }

        long before = threads.getThreadAllocatedBytes(thread);
        for (int i = 0; i < 1000; i++) {
            data.clear();
            capture.capture(world, 0, ids, data);
        }
        long allocated = threads.getThreadAllocatedBytes(thread) - before;

        assertTrue(allocated < 1000, "octets alloués pour 1 000 captures : " + allocated);
    }
}

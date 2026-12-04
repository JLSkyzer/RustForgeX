package dev.rustforgex.commit;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import dev.rustforgex.commit.BufferApplier.Outcome;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import org.junit.jupiter.api.DisplayName;
import org.junit.jupiter.api.Test;

/** C-22, côté Java, contre un monde factice : aucune commande n'atteint le jeu. */
class BufferApplierTest {

    /** Monde factice : un journal des écritures, des chunks absents, des pannes. */
    private static final class FakeWorld implements WorldPort {
        final List<String> writes = new ArrayList<>();
        final Set<Long> unloaded = new HashSet<>();
        boolean authoritative = true;
        boolean writesFail;
        boolean checksFail;
        Integer failingChunk;

        static long key(int x, int z) {
            return ((long) x << 32) ^ (z & 0xFFFF_FFFFL);
        }

        @Override
        public boolean onAuthoritativeThread() {
            return authoritative;
        }

        @Override
        public boolean isChunkLoaded(int dimension, int chunkX, int chunkZ) {
            if (checksFail) {
                throw new IllegalStateException("contrôle");
            }
            return dimension == 0 && !unloaded.contains(key(chunkX, chunkZ));
        }

        @Override
        public boolean isInWorld(int dimension, int x, int y, int z) {
            return y >= -64 && y < 320;
        }

        @Override
        public boolean isKnownState(int stateId) {
            return stateId >= 0 && stateId < 100;
        }

        @Override
        public void setBlock(int dimension, int x, int y, int z, int stateId, int flags) {
            fail();
            writes.add("block " + x + " " + y + " " + z + " " + stateId + " " + flags);
        }

        @Override
        public void scheduleTick(int dimension, int x, int y, int z, int delay, int priority) {
            fail();
            writes.add("tick " + x + " " + delay + " " + priority);
        }

        @Override
        public void markChunkDirty(int dimension, int chunkX, int chunkZ) {
            if (failingChunk != null && failingChunk == chunkX) {
                throw new IllegalStateException("chunk " + chunkX);
            }
            writes.add("dirty " + chunkX + " " + chunkZ);
        }

        private void fail() {
            if (writesFail) {
                throw new IllegalStateException("écriture");
            }
        }
    }

    private final FakeWorld world = new FakeWorld();
    private final List<Throwable> faults = new ArrayList<>();
    private final BufferApplier applier = BufferApplier.forWorld(world, faults::add);

    private static GameCommand block(int x, int y, int state) {
        return new GameCommand.SetBlock(0, x, y, 0, state, 3);
    }

    private static GameCommand dirty(int chunkX) {
        return new GameCommand.MarkChunkDirty(0, chunkX, 0);
    }

    @Test
    @DisplayName("R-220 : chaque commande de monde a son applicateur")
    void worldCommandsAreApplied() {
        assertEquals(Outcome.APPLIED, applier.apply(List.of(block(5, 70, 7))));
        assertEquals(Outcome.APPLIED,
                applier.apply(List.of(new GameCommand.ScheduleTick(0, 1, 2, 3, 4, -3))));
        assertEquals(Outcome.APPLIED, applier.apply(List.of(dirty(1), dirty(2))));
        assertEquals(List.of("block 5 70 0 7 3", "tick 1 4 -3", "dirty 1 0", "dirty 2 0"),
                world.writes);
        assertTrue(faults.isEmpty());
    }

    @Test
    @DisplayName("INV-02 : hors du fil autoritatif, rien n'est écrit")
    void nothingIsWrittenOffTheAuthoritativeThread() {
        world.authoritative = false;
        assertEquals(Outcome.OFF_THREAD, applier.apply(List.of(block(5, 70, 7))));
        assertTrue(world.writes.isEmpty());
    }

    @Test
    @DisplayName("T-315, R-471 : un chunk absent, même voisin d'un bloc posé, fait refuser")
    void anUnloadedChunkRefusesTheBuffer() {
        world.unloaded.add(FakeWorld.key(1, 0));
        // Le bloc est dans le chunk 0, chargé ; son voisin, le chunk 1, ne l'est pas.
        assertEquals(Outcome.INVALID, applier.apply(List.of(block(15, 70, 7))));
        assertEquals(Outcome.INVALID, applier.apply(List.of(dirty(0), dirty(1))));
        assertEquals(Outcome.INVALID,
                applier.apply(List.of(new GameCommand.MarkChunkDirty(9, 0, 0))));
        assertTrue(world.writes.isEmpty(), "aucun effet partiel : " + world.writes);
    }

    @Test
    @DisplayName("R-220 : une commande invalide fait refuser tout le buffer")
    void anInvalidCommandRefusesTheBuffer() {
        for (GameCommand command : List.of(
                block(0, 400, 7), block(0, 70, 500),
                new GameCommand.SetBlock(0, 0, 70, 0, 7, 256),
                new GameCommand.ScheduleTick(0, 0, 70, 0, -1, 0),
                new GameCommand.ScheduleTick(0, 0, 70, 0, 1, 4))) {
            assertEquals(Outcome.INVALID, applier.apply(List.of(command)), command.toString());
        }
        assertTrue(world.writes.isEmpty());
    }

    @Test
    @DisplayName("R-473 : une commande non compensable n'est admise que seule")
    void aCommandThatCannotBeUndoneMustBeAlone() {
        assertEquals(Outcome.INVALID, applier.apply(List.of(dirty(0), block(0, 70, 7))));
        assertEquals(Outcome.INVALID, applier.apply(List.of(block(0, 70, 7), block(1, 70, 7))));
        assertTrue(world.writes.isEmpty());
    }

    @Test
    @DisplayName("R-220 : sans applicateur enregistré, la commande est refusée")
    void aCommandWithoutApplierIsRefused() {
        BufferApplier empty = new BufferApplier(world, faults::add);
        assertEquals(Outcome.INVALID, empty.apply(List.of(dirty(0))));
        assertTrue(world.writes.isEmpty());
    }

    @Test
    @DisplayName("T-313, FM-31 : un échec défait ce qui peut l'être")
    void aFailureAmongCompensableCommandsIsAFault() {
        world.failingChunk = 2;
        assertEquals(Outcome.FAULT, applier.apply(List.of(dirty(1), dirty(2), dirty(3))));
        assertEquals(List.of("dirty 1 0"), world.writes, "la suite n'est pas appliquée");
        assertEquals(1, faults.size());
    }

    @Test
    @DisplayName("FM-30 : une écriture non compensable qui lève est fatale")
    void aFailureOfACommandThatCannotBeUndoneIsFatal() {
        world.writesFail = true;
        assertEquals(Outcome.FATAL, applier.apply(List.of(block(0, 70, 7))));
        assertEquals(1, faults.size());
    }

    @Test
    @DisplayName("FM-30 : une annulation qui lève rend l'échec fatal, les autres sont faites")
    void aFailingCompensationIsFatal() {
        List<String> undone = new ArrayList<>();
        BufferApplier custom = new BufferApplier(world, faults::add);
        custom.register(GameCommand.MarkChunkDirty.class, new CommandApplier<>() {
            @Override
            public boolean isLoaded(GameCommand.MarkChunkDirty c) {
                return true;
            }

            @Override
            public boolean validate(GameCommand.MarkChunkDirty c) {
                return true;
            }

            @Override
            public boolean compensable(GameCommand.MarkChunkDirty c) {
                return true;
            }

            @Override
            public Runnable apply(GameCommand.MarkChunkDirty c) {
                if (c.chunkX() == 3) {
                    throw new IllegalStateException("application");
                }
                return () -> {
                    if (c.chunkX() == 2) {
                        throw new IllegalStateException("annulation");
                    }
                    undone.add("défait " + c.chunkX());
                };
            }
        });

        assertEquals(Outcome.FATAL, custom.apply(List.of(dirty(1), dirty(2), dirty(3))));
        assertEquals(List.of("défait 1"), undone);
        assertEquals(2, faults.size());
    }

    @Test
    @DisplayName("FM-31 : une exception pendant les contrôles ne laisse aucun effet")
    void aFailingCheckIsAFaultWithoutEffect() {
        world.checksFail = true;
        assertEquals(Outcome.FAULT, applier.apply(List.of(dirty(1))));
        assertTrue(world.writes.isEmpty());
        assertEquals(1, faults.size());
    }
}

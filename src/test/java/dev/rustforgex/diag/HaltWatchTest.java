package dev.rustforgex.diag;

import org.junit.jupiter.api.DisplayName;
import org.junit.jupiter.api.Test;

import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Deque;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNull;

/** Observation du passage en {@code HALTED} au moment où il a lieu (T-411, ADR-091). */
class HaltWatchTest {

    private final Map<String, Object> status = new HashMap<>();
    private final Deque<Runnable> queued = new ArrayDeque<>();
    private final List<Incident> incidents = new ArrayList<>();
    private int reads;

    private final HaltWatch watch = new HaltWatch(() -> {
        reads++;
        return new HashMap<>(status);
    }, queued::add, incidents::add);

    private void runQueued() {
        while (!queued.isEmpty()) {
            queued.poll().run();
        }
    }

    @Test
    @DisplayName("T-411 : l'arrêt du runtime est consigné une fois, avec ses panics")
    void theHaltIsRecordedOnceWithItsPanics() {
        status.put("state", "RUNNING");
        status.put("panics", 3L);
        watch.afterPanic();
        runQueued();
        assertEquals(List.of(), incidents);

        status.put("state", "HALTED");
        status.put("panics", 10L);
        watch.afterPanic();
        runQueued();
        watch.afterPanic();
        runQueued();

        assertEquals(1, incidents.size());
        Incident halt = incidents.get(0);
        assertEquals(Incident.Kind.RUNTIME_HALTED, halt.kind());
        assertEquals(10, halt.occurrences());
        assertEquals(ErrorCode.PANIC_CAUGHT, halt.code());
        assertNull(halt.cause());
        assertEquals(2, reads, "une fois l'arrêt consigné, plus aucune lecture");
    }

    @Test
    @DisplayName("T-362 : le halt déclenche l'arrêt côté Java, une seule fois")
    void theHaltStopsTheJavaSideOnce() {
        int[] stops = {0};
        HaltWatch stopping = new HaltWatch(() -> new HashMap<>(status), queued::add,
                incidents::add, () -> stops[0]++);
        status.put("state", "RUNNING");
        stopping.afterPanic();
        runQueued();
        assertEquals(0, stops[0]);

        status.put("state", "HALTED");
        stopping.afterPanic();
        runQueued();
        stopping.afterPanic();
        runQueued();

        assertEquals(1, stops[0]);
        assertEquals(1, incidents.size());
    }

    @Test
    @DisplayName("la lecture du statut se fait hors du fil appelant, une seule en attente")
    void theStatusIsReadOffTheCallingThreadOneAtATime() {
        status.put("state", "RUNNING");
        for (int i = 0; i < 20; i++) {
            watch.afterPanic();
        }
        assertEquals(0, reads, "rien sur le fil appelant");
        assertEquals(1, queued.size());
        runQueued();
        assertEquals(1, reads);
    }

    @Test
    @DisplayName("une panic survenue pendant une lecture en demande une autre")
    void aPanicDuringAReadAsksForAnother() {
        List<HaltWatch> self = new ArrayList<>();
        int[] calls = {0};
        self.add(new HaltWatch(() -> {
            if (calls[0]++ == 0) {
                self.get(0).afterPanic();
                return Map.of("state", "RUNNING", "panics", 9L);
            }
            return Map.of("state", "HALTED", "panics", 10L);
        }, queued::add, incidents::add));

        self.get(0).afterPanic();
        runQueued();

        assertEquals(1, incidents.size());
    }

    @Test
    @DisplayName("un statut illisible ou un exécuteur fermé ne lèvent rien")
    void anUnreadableStatusRaisesNothing() {
        HaltWatch broken = new HaltWatch(() -> {
            throw new IllegalStateException("natif parti");
        }, queued::add, incidents::add);
        broken.afterPanic();
        runQueued();
        HaltWatch absent = new HaltWatch(() -> null, queued::add, incidents::add);
        absent.afterPanic();
        runQueued();
        HaltWatch closed = new HaltWatch(() -> Map.of("state", "HALTED"), task -> {
            throw new java.util.concurrent.RejectedExecutionException();
        }, incidents::add);
        closed.afterPanic();
        closed.afterPanic();
        assertEquals(List.of(), incidents);
    }
}

package dev.rustforgex.diag;

import org.junit.jupiter.api.DisplayName;
import org.junit.jupiter.api.Test;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

/** R-523, ADR-110 : le côté Java arrête le sous-système que le natif a désactivé. */
class SubsystemWatchTest {

    private final List<String> stopped = new ArrayList<>();
    private final SubsystemWatch watch = new SubsystemWatch(stopped::add);

    private static Map<String, Object> status(String name, long panics, boolean disabled) {
        return Map.of("subsystems", List.of(Map.of("name", name, "panics", panics,
                "disabled", disabled, "last_entry", "rfx_test", "last_message", "message")));
    }

    @Test
    @DisplayName("Sous le seuil, rien n'est arrêté")
    void panicsBelowTheThresholdStopNothing() {
        watch.observe(status("database", 2L, false));

        assertEquals(List.of(), stopped);
        assertFalse(watch.disabled("database"));
    }

    @Test
    @DisplayName("Au seuil, le sous-système fautif seul est arrêté, une fois")
    void aDisabledSubsystemIsStoppedOnce() {
        watch.observe(status("database", 3L, true));
        watch.observe(status("database", 3L, true));

        assertEquals(List.of("database"), stopped);
        assertTrue(watch.disabled("database"));
        assertFalse(watch.disabled("analysis"));
    }

    @Test
    @DisplayName("Un statut absent ou d'une autre forme n'arrête rien")
    void anUnreadableStatusStopsNothing() {
        watch.observe(null);
        watch.observe(Map.of());
        watch.observe(Map.of("subsystems", "?"));
        watch.observe(Map.of("subsystems", List.of("?", Map.of("disabled", true))));

        assertEquals(List.of(), stopped);
    }

    @Test
    @DisplayName("Un arrêt qui échoue ne lève pas et n'empêche pas les suivants")
    void aFailingStopDoesNotEscape() {
        SubsystemWatch failing = new SubsystemWatch(name -> {
            stopped.add(name);
            throw new IllegalStateException("arrêt impossible");
        });

        failing.observe(status("analysis", 3L, true));
        failing.observe(status("load_report", 3L, true));

        assertEquals(List.of("analysis", "load_report"), stopped);
    }
}

package dev.rustforgex.launch;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.util.ArrayList;
import java.util.List;
import org.junit.jupiter.api.DisplayName;
import org.junit.jupiter.api.Test;

/** C-04, FM-09 : les premiers échecs de transformation se lisent au journal, bornés. */
class BoundedWarningsTest {

    @Test
    @DisplayName("Seuls les premiers échecs sont écrits, et le dernier le dit")
    void onlyTheFirstFailuresAreWritten() {
        List<String> written = new ArrayList<>();
        List<Integer> built = new ArrayList<>();
        BoundedWarnings warnings = new BoundedWarnings(2, written::add);

        for (int i = 0; i < 5; i++) {
            int rank = i;
            warnings.report(() -> {
                built.add(rank);
                return "échec " + rank + ".";
            });
        }

        assertEquals(2, written.size(), written.toString());
        assertTrue(written.get(0).equals("échec 0."), written.get(0));
        assertTrue(written.get(1).contains("seulement comptés"), written.get(1));
        assertEquals(List.of(0, 1), built, "un message tu n'est pas construit");
    }
}

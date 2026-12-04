package dev.rustforgex.instrument;

import dev.rustforgex.bridge.FakeNativeBridge;
import org.junit.jupiter.api.DisplayName;
import org.junit.jupiter.api.Test;

import java.util.ArrayList;
import java.util.List;

import static org.junit.jupiter.api.Assertions.assertEquals;

/** Enregistrement des unités de travail (C-05) : les erreurs du natif sont remises. */
class ProbeRegistryTest {

    @Test
    @DisplayName("T-411 : une panic à l'enregistrement remet son code ; un refus de place, non")
    void aPanicOnRegistrationHandsItsCodeOn() {
        int[] answer = {-3001};
        FakeNativeBridge bridge = new FakeNativeBridge() {
            @Override
            public int workloadRegister(long handle, byte[] descriptorCbor) {
                return answer[0];
            }
        };
        ProbeRegistry registry =
                new ProbeRegistry(bridge, 1L, new ModOwnerResolver(List::of), false);
        List<Integer> codes = new ArrayList<>();
        registry.onNativeError(codes::add);

        assertEquals(-1, registry.probeIdFor("a/B", "run", "()V"));
        assertEquals(List.of(-3001), codes);

        answer[0] = -1;
        assertEquals(-1, registry.probeIdFor("a/B", "walk", "()V"));
        answer[0] = 4;
        assertEquals(4, registry.probeIdFor("a/B", "jump", "()V"));
        assertEquals(List.of(-3001), codes);
    }
}

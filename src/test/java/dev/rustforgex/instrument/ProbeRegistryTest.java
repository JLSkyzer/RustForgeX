package dev.rustforgex.instrument;

import dev.rustforgex.bridge.FakeNativeBridge;
import org.junit.jupiter.api.DisplayName;
import org.junit.jupiter.api.Test;

import java.util.ArrayList;
import java.util.List;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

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
                new ProbeRegistry(
                bridge, 1L, new ModOwnerResolver(List::of), false, List.of());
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

    @Test
    @DisplayName("PARTIE 5.31 : une unité visée par overrides.disable n'est pas déclarée au natif")
    void aDisabledUnitIsNeitherRegisteredNorProbed() {
        List<byte[]> registered = new ArrayList<>();
        FakeNativeBridge bridge = new FakeNativeBridge() {
            @Override
            public int workloadRegister(long handle, byte[] descriptorCbor) {
                registered.add(descriptorCbor);
                return registered.size() - 1;
            }
        };
        // Sans inventaire, toute classe est « unknown » : le sélecteur la vise par là.
        ProbeRegistry registry = new ProbeRegistry(
                bridge, 1L, new ModOwnerResolver(List::of), false,
                List.of("unknown:a.B#run", "nobody", "unknown:a.B", "other:a.B#walk"));

        assertEquals(-1, registry.probeIdFor("a/B", "run", "()V"));
        assertEquals(-1, registry.probeIdFor("a/B", "run", "(I)V"), "toute surcharge");
        assertEquals(0, registry.probeIdFor("a/B", "walk", "()V"));
        assertEquals(1, registry.probeIdFor("a/C", "run", "()V"));
        assertEquals(2, registered.size());
        assertEquals(2, registry.disabled());
        assertEquals(0, registry.refused() + registry.failed());
        assertTrue(registry.disables("unknown", "a.B", "run"), "nom pointé, depuis une pile");

        ProbeRegistry owner = new ProbeRegistry(
                bridge, 1L, new ModOwnerResolver(List::of), false, List.of(" unknown "));
        assertEquals(-1, owner.probeIdFor("a/C", "run", "()V"));
        assertEquals(2, registered.size());
    }
}

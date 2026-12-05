package dev.rustforgex.bridge;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.util.ArrayList;
import java.util.List;
import java.util.function.Supplier;
import org.junit.jupiter.api.DisplayName;
import org.junit.jupiter.api.Test;

/** Un statut natif illisible se compte et se dit une fois ; il ne disparaît plus. */
class StatusDecoderTest {

    private final List<String> warnings = new ArrayList<>();
    private final StatusDecoder decoder = new StatusDecoder(warnings::add);

    @Test
    @DisplayName("Un statut lisible est rendu, sans compte ni avertissement")
    void aReadableStatusIsReturned() {
        var table = Cbor.map();
        table.put("state", "ACTIVE");
        byte[] blob = Cbor.encode(table);

        assertNotNull(decoder.decode(() -> blob));
        assertEquals(0, decoder.unreadable());
        assertTrue(warnings.isEmpty(), warnings.toString());
    }

    @Test
    @DisplayName("Rien, illisible, pas une table ou une erreur : compté, averti une seule fois")
    void everyUnreadableStatusIsCountedAndWarnedOnce() {
        List<Supplier<byte[]>> broken = List.of(
                () -> null,
                () -> new byte[0],
                () -> new byte[] {(byte) 0xff},
                () -> new byte[] {0x01},
                () -> {
                    throw new IllegalStateException("pont fermé");
                },
                () -> {
                    throw new UnsatisfiedLinkError("natif absent");
                });

        for (Supplier<byte[]> read : broken) {
            assertNull(decoder.decode(read));
        }

        assertEquals(broken.size(), decoder.unreadable());
        assertEquals(1, warnings.size(), warnings.toString());
        assertTrue(warnings.get(0).contains("le jeu tourne normalement"), warnings.get(0));
    }
}

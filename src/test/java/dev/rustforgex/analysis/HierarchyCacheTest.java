package dev.rustforgex.analysis;

import org.junit.jupiter.api.DisplayName;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.Arrays;
import java.util.List;
import java.util.Set;
import java.util.stream.Stream;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNull;

/** Le fichier de la hiérarchie : rien n'en sort qui ne soit exact (ADR-100, R-360). */
class HierarchyCacheTest {

    @TempDir
    Path temp;

    private static byte[] key(int seed) {
        byte[] key = new byte[32];
        Arrays.fill(key, (byte) seed);
        return key;
    }

    private static HierarchyCache.Scan scan() {
        return new HierarchyCache.Scan(
                List.of(new HierarchyCache.Batch(2, new byte[] {1, 2, 3}),
                        new HierarchyCache.Batch(1, new byte[] {4})),
                5, 2, List.of("p/Definer"), Set.of("p/A", "p/B"));
    }

    private static void assertMiss(HierarchyCache.Outcome expected, HierarchyCache.Lookup found,
            String what) {
        assertEquals(expected, found.outcome(), what);
        assertNull(found.scan(), what);
    }

    @Test
    @DisplayName("un format d'une autre version, intact, est périmé et non abîmé")
    void anotherVersionIsStale() throws IOException {
        Path file = temp.resolve("hierarchy.bin");
        HierarchyCache.write(file, key(1), scan());
        byte[] bytes = Files.readAllBytes(file);
        bytes[7]++;
        int end = bytes.length - 32;
        MessageDigest digest = HierarchyCache.sha256();
        digest.update(bytes, 0, end);
        System.arraycopy(digest.digest(), 0, bytes, end, 32);
        Files.write(file, bytes);

        assertMiss(HierarchyCache.Outcome.STALE, HierarchyCache.read(file, key(1)), "version");
    }

    @Test
    @DisplayName("ce qui est écrit se relit à l'identique, sous la même empreinte")
    void aWrittenScanReadsBack() throws IOException {
        Path file = temp.resolve("deep/hierarchy.bin");

        HierarchyCache.write(file, key(1), scan());
        HierarchyCache.Lookup found = HierarchyCache.read(file, key(1));
        assertEquals(HierarchyCache.Outcome.HIT, found.outcome());
        HierarchyCache.Scan read = found.scan();

        assertEquals(2, read.batches().size());
        assertEquals(2, read.batches().get(0).classes());
        assertArrayEquals(new byte[] {1, 2, 3}, read.batches().get(0).cbor());
        assertArrayEquals(new byte[] {4}, read.batches().get(1).cbor());
        assertEquals(5, read.unreadable());
        assertEquals(2, read.definers());
        assertEquals(List.of("p/Definer"), read.definerNames());
        assertEquals(Set.of("p/A", "p/B"), read.mixinTargets());
        try (Stream<Path> left = Files.list(file.getParent())) {
            assertEquals(List.of(file), left.toList(), "aucun fichier temporaire ne reste");
        }
    }

    @Test
    @DisplayName("R-210 : une autre empreinte ne rend rien")
    void anotherKeyYieldsNothing() throws IOException {
        Path file = temp.resolve("hierarchy.bin");
        HierarchyCache.write(file, key(1), scan());

        assertMiss(HierarchyCache.Outcome.STALE, HierarchyCache.read(file, key(2)), "empreinte");
    }

    @Test
    @DisplayName("un octet changé, où qu'il soit, ou un fichier tronqué ne rendent rien")
    void anyDamageYieldsNothing() throws IOException {
        Path file = temp.resolve("hierarchy.bin");
        HierarchyCache.write(file, key(1), scan());
        byte[] good = Files.readAllBytes(file);

        for (int index = 0; index < good.length; index++) {
            byte[] bad = good.clone();
            bad[index] ^= 0x40;
            Files.write(file, bad);
            assertMiss(HierarchyCache.Outcome.CORRUPT, HierarchyCache.read(file, key(1)),
                    "octet " + index);
        }
        for (int length = 0; length < good.length; length++) {
            Files.write(file, Arrays.copyOf(good, length));
            assertMiss(HierarchyCache.Outcome.CORRUPT, HierarchyCache.read(file, key(1)),
                    "longueur " + length);
        }
        Files.write(file, Arrays.copyOf(good, good.length + 1));
        assertMiss(HierarchyCache.Outcome.CORRUPT, HierarchyCache.read(file, key(1)),
                "octet en trop");
    }

    @Test
    @DisplayName("pas de fichier, pas de cache")
    void aMissingFileYieldsNothing() {
        assertMiss(HierarchyCache.Outcome.ABSENT,
                HierarchyCache.read(temp.resolve("absent.bin"), key(1)), "absent");
        assertMiss(HierarchyCache.Outcome.ABSENT, HierarchyCache.read(temp, key(1)),
                "un répertoire n'est pas un fichier abîmé");
    }

    @Test
    @DisplayName("R-362 : au-delà de la borne, un fichier n'est pas lu")
    void anOversizedFileIsNotRead() throws IOException {
        Path file = temp.resolve("hierarchy.bin");
        HierarchyCache.write(file, key(1), scan());

        assertMiss(HierarchyCache.Outcome.CORRUPT,
                HierarchyCache.read(file, key(1), Files.size(file) - 1), "trop grand");
        assertEquals(HierarchyCache.Outcome.HIT,
                HierarchyCache.read(file, key(1), Files.size(file)).outcome());
    }
}

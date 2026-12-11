package dev.rustforgex.analysis;

import dev.rustforgex.bridge.Cbor;
import dev.rustforgex.bridge.CborReader;
import dev.rustforgex.bridge.FakeNativeBridge;
import org.junit.jupiter.api.DisplayName;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;
import org.objectweb.asm.Opcodes;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.Deque;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

/** C-07 côté Java : hiérarchie, pas et classes fournies (ADR-051). */
class CallGraphLinkTest {

    private static final int PUBLIC = Opcodes.ACC_PUBLIC | Opcodes.ACC_SUPER;

    /** Bibliothèque en mémoire, qui note ses lectures. */
    private static final class MemoryLibrary implements ClassLibrary {
        final Map<String, byte[]> classes = new LinkedHashMap<>();
        final Set<String> transformed = new HashSet<>();
        /** Classes d'une couche parente ; les autres sont de la couche du jeu. */
        final Set<String> platform = new HashSet<>();
        final List<String> reads = Collections.synchronizedList(new ArrayList<>());
        volatile boolean failMidway;
        volatile boolean closed;
        /** Empreinte du contenu ; {@code null} pour une installation qui n'en a pas. */
        byte[] key;
        int walks;
        /** Classes par partie ; 0 : une bibliothèque sans découpage. */
        int partSize;
        /** Rang de la classe à laquelle le fil est interrompu ; -1 : jamais. */
        int interruptAt = -1;
        /** Classes rendues au dernier parcours. */
        int visited;

        @Override
        public byte[] contentKey(Pacer pacer) throws IOException, InterruptedException {
            if (key == null) {
                throw new IOException("module sans fichier");
            }
            return key;
        }

        MemoryLibrary add(String key, byte[] bytes) {
            classes.put(key, bytes);
            return this;
        }

        MemoryLibrary plain(String name) {
            return add(name, TestClasses.plain(name, "java/lang/Object", PUBLIC));
        }

        @Override
        public boolean forEachClass(ClassSink sink) throws IOException {
            return forEachClass(0, sink);
        }

        @Override
        public boolean forEachClass(int firstPart, ClassSink sink) throws IOException {
            int index = -1;
            walks++;
            visited = 0;
            for (Map.Entry<String, byte[]> entry : classes.entrySet()) {
                index++;
                if (partSize > 0 && index / partSize < firstPart) {
                    continue;
                }
                if (failMidway && index == classes.size() / 2) {
                    throw new IOException("archive illisible");
                }
                if (index == interruptAt) {
                    Thread.currentThread().interrupt();
                }
                visited++;
                if (!sink.accept(entry.getValue(), !platform.contains(entry.getKey()))) {
                    return false;
                }
                if (partSize > 0 && ((index + 1) % partSize == 0 || index + 1 == classes.size())
                        && !sink.partDone(index / partSize + 1)) {
                    return false;
                }
            }
            return true;
        }

        @Override
        public byte[] read(String internalName) {
            reads.add(internalName);
            return classes.get(internalName);
        }

        @Override
        public Set<String> transformedClasses() {
            return transformed;
        }

        @Override
        public void close() {
            closed = true;
        }
    }

    /** Pont qui note les appels d'analyse et rend les réponses prévues. */
    private static final class RecordingBridge extends FakeNativeBridge {
        final List<List<?>> batches = Collections.synchronizedList(new ArrayList<>());
        final List<String> threads = Collections.synchronizedList(new ArrayList<>());
        final List<String> classNames = new ArrayList<>();
        final List<Boolean> classGiven = new ArrayList<>();
        final Deque<Integer> steps = new ArrayDeque<>();
        volatile byte[] requests;
        volatile int hierarchyReply;
        volatile int classReply;
        volatile int stepCalls;

        @Override
        public int analysisHierarchy(long handle, byte[] entriesCbor) {
            threads.add(Thread.currentThread().getName());
            try {
                batches.add((List<?>) CborReader.decode(entriesCbor));
            } catch (CborReader.InvalidCbor e) {
                throw new AssertionError(e);
            }
            return hierarchyReply;
        }

        @Override
        public int analysisClass(long handle, byte[] nameUtf8, byte[] bytes) {
            classNames.add(new String(nameUtf8, StandardCharsets.UTF_8));
            classGiven.add(bytes != null);
            return classReply;
        }

        @Override
        public synchronized int analysisStep(long handle) {
            stepCalls++;
            Integer reply = steps.poll();
            return reply == null ? 0 : reply;
        }

        @Override
        public byte[] analysisRequests(long handle) {
            return requests;
        }
    }

    private static CallGraphLink link(RecordingBridge bridge, MemoryLibrary library,
            List<Integer> errors) {
        return new CallGraphLink(bridge, FakeNativeBridge.HANDLE, () -> library, 50,
                errors::add, 10L);
    }

    @Test
    @DisplayName("La hiérarchie part par lots, complète, avant tout pas")
    void theHierarchyIsDeclaredInBatches() throws Exception {
        MemoryLibrary library = new MemoryLibrary();
        for (int index = 0; index < CallGraphLink.HIERARCHY_BATCH + 3; index++) {
            library.plain("p/C" + index);
        }
        library.add("p/Final", TestClasses.plain("p/Final", "p/C0", PUBLIC | Opcodes.ACC_FINAL));
        library.add("garbage", "pas une classe".getBytes(StandardCharsets.UTF_8));
        library.add("m/Mixin", TestClasses.mixin("m/Mixin", List.of("p/C1"), List.of("p.C2")));
        RecordingBridge bridge = new RecordingBridge();
        CallGraphLink link = link(bridge, library, new ArrayList<>());
        Set<String> excluded = new HashSet<>(Set.of("p/Final"));

        assertEquals(0, link.step(library, excluded), "pas de pas avant la hiérarchie");
        assertEquals(0, bridge.stepCalls);

        assertTrue(link.declareHierarchy(library, excluded));
        assertTrue(link.hierarchyReady());
        assertEquals(2, bridge.batches.size());
        assertEquals(CallGraphLink.HIERARCHY_BATCH, bridge.batches.get(0).size());
        long expected = CallGraphLink.HIERARCHY_BATCH + 3 + 2;
        assertEquals(expected, link.declared(), "toutes les classes lisibles, mixin compris");
        assertEquals(expected, bridge.batches.stream().mapToLong(List::size).sum());
        assertEquals(1, link.unreadable());
        assertEquals(Set.of("p/Final", "p/C1", "p/C2"), excluded);
        assertEquals(3, link.hidden());

        List<?> finalEntry = bridge.batches.get(1).stream()
                .map(entry -> (List<?>) entry)
                .filter(entry -> "p/Final".equals(entry.get(0)))
                .findFirst().orElseThrow();
        assertEquals("p/C0", finalEntry.get(1));
        assertEquals((long) PUBLIC, finalEntry.get(2), "final retiré : transformée au chargement");
        List<?> first = (List<?>) bridge.batches.get(0).get(0);
        assertEquals(List.of("p/C0", "java/lang/Object", (long) PUBLIC), first);
    }

    @Test
    @DisplayName("Un pas fournit le bytecode demandé, ou l'absence pour une classe exclue")
    void stepsProvideBytesOrAbsence() throws Exception {
        MemoryLibrary library = new MemoryLibrary().plain("p/A").plain("p/Hidden");
        RecordingBridge bridge = new RecordingBridge();
        CallGraphLink link = link(bridge, library, new ArrayList<>());
        Set<String> excluded = new HashSet<>(Set.of("p/Hidden"));
        assertTrue(link.declareHierarchy(library, excluded));

        bridge.steps.addAll(List.of(1, 2, 0));
        bridge.requests = Cbor.encode(List.of("p/A", "p/Hidden", "p/Missing"));
        assertEquals(1, link.step(library, excluded));
        assertEquals(List.of("p/A", "p/Hidden", "p/Missing"), bridge.classNames);
        assertEquals(List.of(true, false, false), bridge.classGiven);
        assertEquals(List.of("p/A", "p/Missing"), library.reads, "une classe exclue n'est pas lue");
        assertEquals(1, link.provided());
        assertEquals(2, link.absent());

        assertEquals(2, link.step(library, excluded));
        assertEquals(1, link.graphs());
        assertEquals(0, link.step(library, excluded));
    }

    @Test
    @DisplayName("Une classe mixin illisible : aucun pas, ses cibles sont inconnues")
    void anUnreadableMixinBlocksTheAnalysis() throws Exception {
        byte[] mixin = TestClasses.mixin("m/M", List.of("p/A"), List.of());
        MemoryLibrary library = new MemoryLibrary().plain("p/A")
                .add("m/M", Arrays.copyOf(mixin, mixin.length - 12));
        RecordingBridge bridge = new RecordingBridge();
        CallGraphLink link = link(bridge, library, new ArrayList<>());
        assertFalse(link.declareHierarchy(library, new HashSet<>()));
        assertFalse(link.hierarchyReady());
        assertEquals(1, link.unreadableMixins());
        assertEquals(0, link.step(library, Set.of()));
        assertEquals(0, bridge.stepCalls);
    }

    @Test
    @DisplayName("Une classe du jeu qui peut définir des classes : monde ouvert (ADR-077)")
    void aClassDefinerInTheGameLayerOpensTheWorld() throws Exception {
        MemoryLibrary game = new MemoryLibrary().plain("p/A")
                .add("p/D", TestClasses.definer("p/D"));
        RecordingBridge bridge = new RecordingBridge();
        CallGraphLink link = link(bridge, game, new ArrayList<>());
        assertTrue(link.declareHierarchy(game, new HashSet<>()));
        assertTrue(link.hierarchyReady(), "l'analyse démarre, elle ne refuse plus");
        assertTrue(link.openWorld());
        assertEquals(1, link.definers());
        assertEquals(
                List.of(List.of(CallGraphLink.OPEN_WORLD_MARKER, "", 0L)),
                bridge.batches.get(bridge.batches.size() - 1),
                "le marqueur part en dernier, seul dans son lot");

        // La même classe dans une couche parente (chargeur de la plateforme) : sans effet.
        MemoryLibrary parent = new MemoryLibrary().plain("p/A")
                .add("p/D", TestClasses.definer("p/D"));
        parent.platform.add("p/D");
        CallGraphLink ready = link(new RecordingBridge(), parent, new ArrayList<>());
        assertTrue(ready.declareHierarchy(parent, new HashSet<>()));
        assertEquals(0, ready.definers());
        assertFalse(ready.openWorld(), "sans classe capable de définir, le monde reste fermé");
    }

    @Test
    @DisplayName("Un lot refusé ou une archive illisible : aucun pas")
    void anIncompleteHierarchyBlocksTheAnalysis() throws Exception {
        MemoryLibrary library = new MemoryLibrary().plain("p/A").plain("p/B");
        RecordingBridge refusing = new RecordingBridge();
        refusing.hierarchyReply = -1000;
        List<Integer> errors = new ArrayList<>();
        CallGraphLink refused = link(refusing, library, errors);
        assertFalse(refused.declareHierarchy(library, new HashSet<>()));
        assertEquals(List.of(-1000), errors);
        assertEquals(1, refused.rejected());
        assertFalse(refused.hierarchyReady());

        library.failMidway = true;
        CallGraphLink failing = link(new RecordingBridge(), library, new ArrayList<>());
        assertThrows(IOException.class, () -> failing.declareHierarchy(library, new HashSet<>()));
        assertFalse(failing.hierarchyReady());
    }

    @Test
    @DisplayName("Un refus du natif pendant un pas est compté et transmis")
    void refusalsDuringAStepAreReported() throws Exception {
        MemoryLibrary library = new MemoryLibrary().plain("p/A");
        RecordingBridge bridge = new RecordingBridge();
        List<Integer> errors = new ArrayList<>();
        CallGraphLink link = link(bridge, library, errors);
        assertTrue(link.declareHierarchy(library, new HashSet<>()));

        bridge.steps.add(-3001);
        assertEquals(-3001, link.step(library, Set.of()));
        bridge.steps.add(1);
        bridge.requests = Cbor.encode(List.of("p/A"));
        bridge.classReply = -1000;
        assertEquals(-1000, link.step(library, Set.of()));
        assertEquals(List.of(-3001, -1000), errors);
        assertEquals(2, link.rejected());
        assertEquals(0, link.provided(), "refusée, donc pas comptée");
    }

    /** Une installation avec tout ce que la reprise doit rendre. */
    private static MemoryLibrary keyed() {
        MemoryLibrary library = new MemoryLibrary();
        for (int index = 0; index < CallGraphLink.HIERARCHY_BATCH + 3; index++) {
            library.plain("p/C" + index);
        }
        library.add("p/Final", TestClasses.plain("p/Final", "p/C0", PUBLIC | Opcodes.ACC_FINAL));
        library.add("garbage", "pas une classe".getBytes(StandardCharsets.UTF_8));
        library.add("m/Mixin", TestClasses.mixin("m/Mixin", List.of("p/C1"), List.of()));
        library.add("p/D", TestClasses.definer("p/D"));
        library.key = new byte[32];
        return library;
    }

    private static CallGraphLink caching(RecordingBridge bridge, MemoryLibrary library,
            java.nio.file.Path cache, List<Integer> errors) {
        return new CallGraphLink(bridge, FakeNativeBridge.HANDLE, () -> library, 50,
                errors::add, 10L, cache);
    }

    @Test
    @DisplayName("ADR-100 : au lancement suivant, le natif reçoit la même chose sans relecture")
    void theSecondRunReplaysTheCache(@TempDir java.nio.file.Path temp) throws Exception {
        java.nio.file.Path cache = temp.resolve("hierarchy.bin");
        MemoryLibrary library = keyed();
        RecordingBridge scanned = new RecordingBridge();
        Set<String> first = new HashSet<>(Set.of("p/Final"));
        CallGraphLink scanning = caching(scanned, library, cache, new ArrayList<>());
        assertTrue(scanning.declareHierarchy(library, first));
        assertFalse(scanning.fromCache());
        assertEquals(1, library.walks);
        assertCache(scanning, 0, 1, 0);
        assertEquals(java.nio.file.Files.size(cache), scanning.cacheBytes());

        RecordingBridge replayed = new RecordingBridge();
        Set<String> second = new HashSet<>(Set.of("p/Final"));
        CallGraphLink replaying = caching(replayed, library, cache, new ArrayList<>());
        assertTrue(replaying.declareHierarchy(library, second));

        assertEquals(1, library.walks, "aucune classe relue");
        assertTrue(replaying.fromCache());
        assertCache(replaying, 1, 0, 0);
        assertEquals(java.nio.file.Files.size(cache), replaying.cacheBytes());
        assertTrue(replaying.hierarchyReady());
        assertEquals(scanned.batches, replayed.batches, "mêmes lots, marqueur compris");
        assertEquals(first, second);
        assertEquals(scanning.declared(), replaying.declared());
        assertEquals(scanning.unreadable(), replaying.unreadable());
        assertEquals(scanning.definers(), replaying.definers());
        assertEquals(scanning.hidden(), replaying.hidden());
        assertTrue(replaying.openWorld());
    }

    @Test
    @DisplayName("ADR-100 : un contenu changé fait tout relire, et remplace le cache")
    void aChangedInstallationIsScannedAgain(@TempDir java.nio.file.Path temp) throws Exception {
        java.nio.file.Path cache = temp.resolve("hierarchy.bin");
        MemoryLibrary library = keyed();
        assertTrue(caching(new RecordingBridge(), library, cache, new ArrayList<>())
                .declareHierarchy(library, new HashSet<>()));

        library.key = new byte[32];
        library.key[7] = 1;
        library.plain("p/Added");
        CallGraphLink changed =
                caching(new RecordingBridge(), library, cache, new ArrayList<>());
        assertTrue(changed.declareHierarchy(library, new HashSet<>()));
        assertFalse(changed.fromCache());
        assertEquals(2, library.walks);
        assertCache(changed, 0, 1, 0);

        CallGraphLink next = caching(new RecordingBridge(), library, cache, new ArrayList<>());
        assertTrue(next.declareHierarchy(library, new HashSet<>()));
        assertTrue(next.fromCache());
        assertEquals(changed.declared(), next.declared());
    }

    @Test
    @DisplayName("ADR-100 : sans empreinte, rien n'est écrit et tout est lu comme avant")
    void withoutAKeyNothingIsCached(@TempDir java.nio.file.Path temp) throws Exception {
        java.nio.file.Path cache = temp.resolve("hierarchy.bin");
        MemoryLibrary library = keyed();
        library.key = null;

        CallGraphLink link = caching(new RecordingBridge(), library, cache, new ArrayList<>());

        assertTrue(link.declareHierarchy(library, new HashSet<>()));
        assertFalse(java.nio.file.Files.exists(cache));
        assertCache(link, 0, 0, 0);
        assertEquals(0, link.cacheBytes());
    }

    @Test
    @DisplayName("ADR-100 : une lecture sans analyse possible n'est pas gardée")
    void aFailedScanIsNotCached(@TempDir java.nio.file.Path temp) throws Exception {
        java.nio.file.Path cache = temp.resolve("hierarchy.bin");
        byte[] mixin = TestClasses.mixin("m/M", List.of("p/C1"), List.of());
        MemoryLibrary unreadable = keyed()
                .add("m/M", Arrays.copyOf(mixin, mixin.length - 12));
        assertFalse(caching(new RecordingBridge(), unreadable, cache, new ArrayList<>())
                .declareHierarchy(unreadable, new HashSet<>()));
        assertFalse(java.nio.file.Files.exists(cache));

        MemoryLibrary library = keyed();
        RecordingBridge refusing = new RecordingBridge();
        refusing.hierarchyReply = -1000;
        assertFalse(caching(refusing, library, cache, new ArrayList<>())
                .declareHierarchy(library, new HashSet<>()));
        assertFalse(java.nio.file.Files.exists(cache));
    }

    @Test
    @DisplayName("ADR-100 : un cache refusé par le natif est effacé, et aucun pas ne suit")
    void aRefusedReplayDropsTheCache(@TempDir java.nio.file.Path temp) throws Exception {
        java.nio.file.Path cache = temp.resolve("hierarchy.bin");
        MemoryLibrary library = keyed();
        assertTrue(caching(new RecordingBridge(), library, cache, new ArrayList<>())
                .declareHierarchy(library, new HashSet<>()));

        RecordingBridge refusing = new RecordingBridge();
        refusing.hierarchyReply = -1000;
        List<Integer> errors = new ArrayList<>();
        CallGraphLink link = caching(refusing, library, cache, errors);

        assertFalse(link.declareHierarchy(library, new HashSet<>()));
        assertFalse(link.hierarchyReady());
        assertEquals(List.of(-1000), errors);
        assertFalse(java.nio.file.Files.exists(cache));
        assertCache(link, 0, 1, 0);
    }

    /** Une installation découpée, plus grande que plusieurs points de reprise (ADR-111). */
    private static MemoryLibrary parted() {
        return parted(2);
    }

    private static MemoryLibrary parted(int checkpoints) {
        MemoryLibrary library = new MemoryLibrary();
        // Dans la première partie : ce qu'une reprise ne relira pas et doit donc retenir.
        library.add("m/Mixin", TestClasses.mixin("m/Mixin", List.of("p/C1"), List.of()));
        library.add("p/D", TestClasses.definer("p/D"));
        library.add("garbage", "pas une classe".getBytes(StandardCharsets.UTF_8));
        for (int index = 0; index < checkpoints * CallGraphLink.CHECKPOINT_CLASSES + 100;
                index++) {
            library.plain("p/C" + index);
        }
        library.partSize = CallGraphLink.HIERARCHY_BATCH - 96;
        library.key = new byte[32];
        return library;
    }

    private static List<Object> names(RecordingBridge bridge) {
        return bridge.batches.stream().<Object>flatMap(List::stream)
                .map(entry -> (Object) ((List<?>) entry).get(0))
                .toList();
    }

    /** Lit jusqu'à l'interruption, au rang donné. */
    private static CallGraphLink interrupted(MemoryLibrary library, java.nio.file.Path cache,
            int at) {
        library.interruptAt = at;
        CallGraphLink link =
                caching(new RecordingBridge(), library, cache, new ArrayList<>());
        assertThrows(InterruptedException.class,
                () -> link.declareHierarchy(library, new HashSet<>()));
        Thread.interrupted();
        library.interruptAt = -1;
        return link;
    }

    @Test
    @DisplayName("ADR-111 : une lecture interrompue reprend où elle en était, sans rien perdre")
    void anInterruptedScanResumes(@TempDir java.nio.file.Path temp) throws Exception {
        java.nio.file.Path cache = temp.resolve("hierarchy.bin");
        java.nio.file.Path partial = temp.resolve("hierarchy.bin.part");
        MemoryLibrary library = parted();

        CallGraphLink first = interrupted(library, cache, CallGraphLink.CHECKPOINT_CLASSES + 5000);

        assertFalse(first.hierarchyReady());
        assertEquals(0, first.step(library, Set.of()), "aucun pas sur une hiérarchie partielle");
        assertFalse(java.nio.file.Files.exists(cache), "le cache complet n'est pas écrit");
        assertTrue(java.nio.file.Files.exists(partial), "un point de reprise est gardé");
        assertFalse(HierarchyCache.read(partial, library.key).outcome()
                        == HierarchyCache.Outcome.HIT,
                "un point de reprise ne se lit pas comme une hiérarchie complète");

        RecordingBridge bridge = new RecordingBridge();
        CallGraphLink second = caching(bridge, library, cache, new ArrayList<>());
        Set<String> excluded = new HashSet<>();
        assertTrue(second.declareHierarchy(library, excluded));

        assertTrue(library.visited <= library.classes.size() - CallGraphLink.CHECKPOINT_CLASSES,
                "les parties gardées ne sont pas relues : " + library.visited);
        assertTrue(second.hierarchyReady());
        assertFalse(second.fromCache());

        // La même chose qu'une lecture d'un seul tenant.
        MemoryLibrary whole = parted();
        RecordingBridge reference = new RecordingBridge();
        CallGraphLink once = link(reference, whole, new ArrayList<>());
        Set<String> expected = new HashSet<>();
        assertTrue(once.declareHierarchy(whole, expected));
        assertEquals(names(reference), names(bridge));
        assertEquals(expected, excluded, "les cibles de mixin d'avant l'interruption");
        assertEquals(once.declared(), second.declared());
        assertEquals(once.unreadable(), second.unreadable());
        assertEquals(once.definers(), second.definers());
        assertTrue(second.openWorld());

        assertTrue(java.nio.file.Files.exists(cache));
        assertFalse(java.nio.file.Files.exists(partial), "remplacé par le cache complet");
    }

    @Test
    @DisplayName("ADR-111 : deux interruptions de suite avancent toutes les deux")
    void progressAccumulatesAcrossRuns(@TempDir java.nio.file.Path temp) throws Exception {
        java.nio.file.Path cache = temp.resolve("hierarchy.bin");
        MemoryLibrary library = parted(4);
        interrupted(library, cache, CallGraphLink.CHECKPOINT_CLASSES + 5000);
        interrupted(library, cache, 3 * CallGraphLink.CHECKPOINT_CLASSES + 1500);
        assertTrue(library.visited < 2 * CallGraphLink.CHECKPOINT_CLASSES,
                "le deuxième lancement repart du premier point : " + library.visited);

        RecordingBridge bridge = new RecordingBridge();
        CallGraphLink link = caching(bridge, library, cache, new ArrayList<>());
        assertTrue(link.declareHierarchy(library, new HashSet<>()));

        assertTrue(library.visited <= library.classes.size()
                - 2 * CallGraphLink.CHECKPOINT_CLASSES,
                "le troisième repart du deuxième point : " + library.visited);
        assertEquals(library.classes.size() - 1L, link.declared());
        List<Object> sent = names(bridge).stream()
                .filter(name -> !CallGraphLink.OPEN_WORLD_MARKER.equals(name))
                .toList();
        assertEquals(new HashSet<>(sent).size(), sent.size(), "aucune classe deux fois");
    }

    @Test
    @DisplayName("ADR-111 : un contenu changé fait ignorer le point de reprise")
    void aPartialScanOfAnotherContentIsIgnored(@TempDir java.nio.file.Path temp)
            throws Exception {
        java.nio.file.Path cache = temp.resolve("hierarchy.bin");
        MemoryLibrary library = parted();
        interrupted(library, cache, CallGraphLink.CHECKPOINT_CLASSES + 5000);

        library.key = new byte[32];
        library.key[3] = 1;
        CallGraphLink link = caching(new RecordingBridge(), library, cache, new ArrayList<>());
        assertTrue(link.declareHierarchy(library, new HashSet<>()));

        assertEquals(library.classes.size(), library.visited, "tout est relu");
        assertEquals(library.classes.size() - 1L, link.declared());
    }

    @Test
    @DisplayName("ADR-111 : un point de reprise abîmé est compté, effacé, et tout est relu")
    void aCorruptPartialScanIsPurged(@TempDir java.nio.file.Path temp) throws Exception {
        java.nio.file.Path cache = temp.resolve("hierarchy.bin");
        java.nio.file.Path partial = temp.resolve("hierarchy.bin.part");
        java.nio.file.Files.write(partial, new byte[] {1, 2, 3});
        MemoryLibrary library = parted();
        library.partSize = 0;

        CallGraphLink link = caching(new RecordingBridge(), library, cache, new ArrayList<>());
        assertTrue(link.declareHierarchy(library, new HashSet<>()));

        assertEquals(library.classes.size(), library.visited);
        assertEquals(1, link.cacheCorrupt());
        assertFalse(java.nio.file.Files.exists(partial));
    }

    @Test
    @DisplayName("ADR-111 : un point de reprise refusé par le natif est effacé, aucun pas")
    void aRefusedPartialScanIsDropped(@TempDir java.nio.file.Path temp) throws Exception {
        java.nio.file.Path cache = temp.resolve("hierarchy.bin");
        MemoryLibrary library = parted();
        interrupted(library, cache, CallGraphLink.CHECKPOINT_CLASSES + 5000);

        RecordingBridge refusing = new RecordingBridge();
        refusing.hierarchyReply = -1000;
        CallGraphLink link = caching(refusing, library, cache, new ArrayList<>());

        assertFalse(link.declareHierarchy(library, new HashSet<>()));
        assertFalse(link.hierarchyReady());
        assertFalse(java.nio.file.Files.exists(temp.resolve("hierarchy.bin.part")));
    }

    @Test
    @DisplayName("ADR-111 : rien n'est gardé après un mixin illisible")
    void noCheckpointPastAnUnreadableMixin(@TempDir java.nio.file.Path temp) throws Exception {
        java.nio.file.Path cache = temp.resolve("hierarchy.bin");
        byte[] mixin = TestClasses.mixin("m/M", List.of("p/C1"), List.of());
        MemoryLibrary library = new MemoryLibrary()
                .add("m/M", Arrays.copyOf(mixin, mixin.length - 12));
        parted().classes.forEach(library::add);
        library.partSize = 4_000;
        library.key = new byte[32];

        interrupted(library, cache, CallGraphLink.CHECKPOINT_CLASSES + 5000);

        assertFalse(java.nio.file.Files.exists(temp.resolve("hierarchy.bin.part")));
    }

    private static void assertCache(CallGraphLink link, long hits, long misses, long corrupt) {
        assertEquals(hits, link.cacheHits(), "succès");
        assertEquals(misses, link.cacheMisses(), "échecs");
        assertEquals(corrupt, link.cacheCorrupt(), "abîmés");
    }

    @Test
    @DisplayName("R-542 : un cache abîmé est compté, effacé, et tout est relu")
    void aCorruptCacheIsPurged(@TempDir java.nio.file.Path temp) throws Exception {
        java.nio.file.Path cache = temp.resolve("hierarchy.bin");
        java.nio.file.Files.write(cache, new byte[] {1, 2, 3});
        // La lecture échoue : rien ne remplacera le fichier, seule la purge l'enlève.
        byte[] mixin = TestClasses.mixin("m/M", List.of("p/C1"), List.of());
        MemoryLibrary library = keyed().add("m/M", Arrays.copyOf(mixin, mixin.length - 12));
        CallGraphLink link = caching(new RecordingBridge(), library, cache, new ArrayList<>());

        assertFalse(link.declareHierarchy(library, new HashSet<>()));

        assertEquals(1, library.walks);
        assertCache(link, 0, 1, 1);
        assertFalse(java.nio.file.Files.exists(cache));
    }

    @Test
    @DisplayName("Les demandes se décodent ; un blob illisible est une erreur, pas un vide")
    void requestsAreDecoded() {
        assertEquals(List.of(), CallGraphLink.requested(null));
        assertEquals(List.of("a/B", "c/D"),
                CallGraphLink.requested(Cbor.encode(List.of("a/B", "c/D"))));
        assertThrows(IllegalStateException.class,
                () -> CallGraphLink.requested(new byte[] {(byte) 0xff}));
        assertThrows(IllegalStateException.class,
                () -> CallGraphLink.requested(Cbor.encode("a/B")));
    }

    @Test
    @DisplayName("La pause ramène la part du fil à son budget")
    void thePauseKeepsTheBudget() {
        assertEquals(190, CallGraphLink.pauseMillis(10_000_000L, 5));
        assertEquals(10, CallGraphLink.pauseMillis(10_000_000L, 50));
        assertEquals(0, CallGraphLink.pauseMillis(-5L, 5));
    }

    @Test
    @DisplayName("Le fil déclare, avance, puis s'arrête et ferme les archives")
    void theThreadRunsAndStops() throws InterruptedException {
        MemoryLibrary library = new MemoryLibrary().plain("p/A");
        RecordingBridge bridge = new RecordingBridge();
        CallGraphLink link = link(bridge, library, new ArrayList<>());
        link.start();
        long deadline = System.nanoTime() + 5_000_000_000L;
        while (bridge.stepCalls < 2 && System.nanoTime() < deadline) {
            Thread.sleep(5L);
        }
        assertTrue(bridge.stepCalls >= 2, "le fil avance après l'attente");
        assertTrue(link.running());
        assertEquals(List.of(CallGraphLink.THREAD_NAME), bridge.threads);
        link.stop();
        assertFalse(link.running());
        assertTrue(library.closed);
    }
}

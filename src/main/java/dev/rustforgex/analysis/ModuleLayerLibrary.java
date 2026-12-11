package dev.rustforgex.analysis;

import java.io.IOException;
import java.io.InputStream;
import java.io.UncheckedIOException;
import java.lang.module.ModuleDescriptor;
import java.lang.module.ModuleReader;
import java.lang.module.ModuleReference;
import java.lang.module.ResolvedModule;
import java.net.URI;
import java.nio.charset.StandardCharsets;
import java.nio.file.FileSystemNotFoundException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.ProviderNotFoundException;
import java.security.MessageDigest;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Comparator;
import java.util.Deque;
import java.util.HashMap;
import java.util.HashSet;
import java.util.IdentityHashMap;
import java.util.Iterator;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import java.util.TreeSet;
import java.util.stream.Stream;

/**
 * Les classes d'une couche de modules et de toutes ses ancêtres.
 *
 * <p>Composant : C-07 (ADR-051). Maturité : {@code STABLE}.
 *
 * <p>Avec Forge, la couche du jeu contient Minecraft et les mods ; ses ancêtres, les
 * bibliothèques, les services de lancement et le JDK. Les parcourir toutes donne la
 * hiérarchie complète de ce que le jeu peut charger, sans rien charger : les archives
 * sont lues par leur {@link ModuleReader}, comme le ferait le chargeur.
 *
 * <p>Un paquet appartient au premier module qui le déclare, couche du jeu d'abord :
 * une classe homonyme plus loin serait masquée, et elle est sautée.
 */
public final class ModuleLayerLibrary implements ClassLibrary {

    private static final String CLASS_SUFFIX = ".class";
    private static final String ACCESS_TRANSFORMER = "META-INF/accesstransformer.cfg";
    private static final String CORE_MODS = "META-INF/coremods.json";

    private final List<ModuleReference> modules;
    /** Les modules de la couche de départ sont les premiers de {@link #modules}. */
    private final int gameModules;
    private final ModuleReader[] readers;
    private final Map<String, Integer> packageOwners = new HashMap<>();
    private int hashedFiles;
    private long hashedBytes;

    /** Octets hachés entre deux pauses de budget. */
    private static final int PACE_BYTES = 4 << 20;

    private ModuleLayerLibrary(List<ModuleReference> modules, int gameModules) {
        this.modules = List.copyOf(modules);
        this.gameModules = gameModules;
        this.readers = new ModuleReader[modules.size()];
        for (int index = 0; index < modules.size(); index++) {
            for (String pkg : modules.get(index).descriptor().packages()) {
                packageOwners.putIfAbsent(pkg, index);
            }
        }
    }

    /**
     * @param layer couche de départ, en jeu celle du mod
     * @return la bibliothèque de cette couche et de ses ancêtres
     */
    public static ModuleLayerLibrary of(ModuleLayer layer) {
        List<ModuleReference> modules = new ArrayList<>();
        Set<String> names = new HashSet<>();
        Set<ModuleLayer> seen = Collections.newSetFromMap(new IdentityHashMap<>());
        Deque<ModuleLayer> pending = new ArrayDeque<>(List.of(layer));
        int gameModules = 0;
        while (!pending.isEmpty()) {
            ModuleLayer current = pending.poll();
            if (!seen.add(current)) {
                continue;
            }
            current.configuration().modules().stream()
                    .sorted(Comparator.comparing(ResolvedModule::name))
                    .filter(module -> names.add(module.name()))
                    .forEach(module -> modules.add(module.reference()));
            if (current == layer) {
                gameModules = modules.size();
            }
            pending.addAll(current.parents());
        }
        return new ModuleLayerLibrary(modules, gameModules);
    }

    /** @return le nombre de modules parcourus */
    public int moduleCount() {
        return modules.size();
    }

    @Override
    public boolean forEachClass(ClassSink sink) throws IOException {
        return forEachClass(0, sink);
    }

    /** Une partie par module, dans l'ordre du parcours, qui est aussi celui de l'empreinte. */
    @Override
    public boolean forEachClass(int firstPart, ClassSink sink) throws IOException {
        for (int index = firstPart; index < modules.size(); index++) {
            ModuleReader reader = reader(index);
            try (Stream<String> entries = entries(index, reader)) {
                Iterator<String> names = entries.iterator();
                while (names.hasNext()) {
                    String entry = names.next();
                    if (!ownsClass(index, entry)) {
                        continue;
                    }
                    Optional<InputStream> stream = reader.open(entry);
                    if (stream.isEmpty()) {
                        continue;
                    }
                    byte[] bytes;
                    try (InputStream in = stream.get()) {
                        bytes = in.readAllBytes();
                    }
                    if (!sink.accept(bytes, index < gameModules)) {
                        return false;
                    }
                }
            } catch (UncheckedIOException e) {
                throw e.getCause();
            }
            if (!sink.partDone(index + 1)) {
                return false;
            }
        }
        return true;
    }

    /**
     * Entrées d'un module.
     *
     * <p>Le lecteur des modules de Forge (securejarhandler 2.1.10,
     * {@code JarModuleFinder.JarModuleReader}) renvoie {@code null} pour {@code list()},
     * contre le contrat de {@link ModuleReader}. Son emplacement est alors la racine du
     * système de fichiers du module, que l'on parcourt.
     *
     * @throws IOException si le module ne peut être énuméré par aucune des deux voies
     */
    private Stream<String> entries(int index, ModuleReader reader) throws IOException {
        Stream<String> listed = reader.list();
        if (listed != null) {
            return listed;
        }
        ModuleReference module = modules.get(index);
        URI location = module.location().orElseThrow(() -> new IOException(
                "module " + module.descriptor().name() + " sans emplacement ni liste"));
        Path root;
        try {
            root = Path.of(location);
        } catch (FileSystemNotFoundException | IllegalArgumentException
                | ProviderNotFoundException e) {
            throw new IOException("module " + module.descriptor().name()
                    + " illisible à " + location, e);
        }
        return Files.walk(root)
                .filter(Files::isRegularFile)
                .map(path -> root.relativize(path).toString().replace('\\', '/'))
                .map(name -> name.startsWith("/") ? name.substring(1) : name);
    }

    /** {@code true} si l'entrée est une classe ordinaire que ce module fournit. */
    private boolean ownsClass(int index, String entry) {
        if (!entry.endsWith(CLASS_SUFFIX) || entry.startsWith("META-INF/")
                || entry.endsWith("module-info.class") || entry.endsWith("package-info.class")) {
            return false;
        }
        int slash = entry.lastIndexOf('/');
        if (slash <= 0) {
            return false;
        }
        Integer owner = packageOwners.get(entry.substring(0, slash).replace('/', '.'));
        return owner != null && owner == index;
    }

    @Override
    public byte[] read(String internalName) {
        int slash = internalName.lastIndexOf('/');
        if (slash <= 0) {
            return null;
        }
        Integer owner = packageOwners.get(internalName.substring(0, slash).replace('/', '.'));
        if (owner == null) {
            return null;
        }
        try {
            Optional<InputStream> stream = reader(owner).open(internalName + CLASS_SUFFIX);
            if (stream.isEmpty()) {
                return null;
            }
            try (InputStream in = stream.get()) {
                return in.readAllBytes();
            }
        } catch (IOException | RuntimeException e) {
            return null;
        }
    }

    @Override
    public Set<String> transformedClasses() throws IOException {
        Set<String> classes = new HashSet<>();
        for (int index = 0; index < modules.size(); index++) {
            List<String> unknown =
                    TransformationServices.unknownProviders(modules.get(index).descriptor());
            if (!unknown.isEmpty()) {
                throw new IOException("service de transformation inconnu " + unknown
                        + " dans le module " + modules.get(index).descriptor().name()
                        + " : ses cibles ne sont pas connues");
            }
            String accessTransformer = text(index, ACCESS_TRANSFORMER);
            if (accessTransformer != null) {
                TransformedClasses.accessTransformer(accessTransformer, classes);
            }
            String coreMods = text(index, CORE_MODS);
            if (coreMods == null) {
                continue;
            }
            for (String path : TransformedClasses.coreModScripts(coreMods)) {
                String script = text(index, path.startsWith("/") ? path.substring(1) : path);
                if (script == null) {
                    // Un coremod déclaré mais introuvable : ses cibles sont inconnues.
                    throw new IOException("coremod introuvable : " + path);
                }
                TransformedClasses.coreModScript(script, classes);
                List<String> data = TransformedClasses.coreModDataFiles(script);
                if (data.isEmpty() && TransformedClasses.loadsData(script)) {
                    throw new IOException("coremod qui charge des données non nommées : "
                            + path);
                }
                for (String file : data) {
                    String content =
                            text(index, file.startsWith("/") ? file.substring(1) : file);
                    if (content == null) {
                        throw new IOException("données de coremod introuvables : " + file);
                    }
                    TransformedClasses.coreModScript(content, classes);
                }
            }
        }
        return classes;
    }

    /**
     * L'empreinte prend, module après module et dans l'ordre du parcours : son nom, sa
     * couche, ses paquets, puis la taille et le SHA-256 de chacun de ses fichiers
     * ({@link BackingFiles}). La version de Java en tête ; son image de modules est le
     * fichier des modules du JDK. Les chemins n'y entrent pas.
     */
    @Override
    public byte[] contentKey(Pacer pacer) throws IOException, InterruptedException {
        MessageDigest key = HierarchyCache.sha256();
        update(key, "rfx-hierarchie-1 " + System.getProperty("java.version"));
        Map<Path, byte[]> hashed = new HashMap<>();
        long bytes = 0;
        for (int index = 0; index < modules.size(); index++) {
            ModuleDescriptor descriptor = modules.get(index).descriptor();
            List<Path> files;
            try {
                files = BackingFiles.of(modules.get(index).location()
                        .orElseThrow(() -> new IOException("sans emplacement")));
            } catch (IOException e) {
                throw new IOException("module " + descriptor.name() + " : " + e.getMessage(), e);
            }
            update(key, descriptor.name() + (index < gameModules ? " jeu " : " parent ")
                    + files.size() + " " + String.join(",", new TreeSet<>(descriptor.packages())));
            for (Path file : files) {
                byte[] hash = hashed.get(file);
                if (hash == null) {
                    hash = hash(file, pacer);
                    hashed.put(file, hash);
                    bytes += Files.size(file);
                }
                key.update(hash);
            }
        }
        hashedFiles = hashed.size();
        hashedBytes = bytes;
        return key.digest();
    }

    /** @return les fichiers hachés par la dernière empreinte */
    int hashedFiles() {
        return hashedFiles;
    }

    /** @return les octets hachés par la dernière empreinte */
    long hashedBytes() {
        return hashedBytes;
    }

    private static void update(MessageDigest digest, String line) {
        digest.update(line.getBytes(StandardCharsets.UTF_8));
        digest.update((byte) '\n');
    }

    /** Visible dans le paquet pour les tests. */
    static byte[] hash(Path file, Pacer pacer) throws IOException, InterruptedException {
        MessageDigest digest = HierarchyCache.sha256();
        byte[] buffer = new byte[1 << 16];
        long since = System.nanoTime();
        int unpaced = 0;
        try (InputStream in = Files.newInputStream(file)) {
            for (int read = in.read(buffer); read >= 0; read = in.read(buffer)) {
                digest.update(buffer, 0, read);
                unpaced += read;
                if (unpaced >= PACE_BYTES) {
                    pacer.after(System.nanoTime() - since);
                    since = System.nanoTime();
                    unpaced = 0;
                }
            }
        }
        pacer.after(System.nanoTime() - since);
        return digest.digest();
    }

    /** Contenu texte d'une ressource du module, ou {@code null} si elle n'existe pas. */
    private String text(int index, String resource) throws IOException {
        Optional<InputStream> stream = reader(index).open(resource);
        if (stream.isEmpty()) {
            return null;
        }
        try (InputStream in = stream.get()) {
            return new String(in.readAllBytes(), StandardCharsets.UTF_8);
        }
    }

    private ModuleReader reader(int index) throws IOException {
        if (readers[index] == null) {
            readers[index] = modules.get(index).open();
        }
        return readers[index];
    }

    @Override
    public void close() {
        for (int index = 0; index < readers.length; index++) {
            if (readers[index] != null) {
                try {
                    readers[index].close();
                } catch (IOException e) {
                    // Rien à faire : l'archive était ouverte en lecture seule.
                }
                readers[index] = null;
            }
        }
    }
}

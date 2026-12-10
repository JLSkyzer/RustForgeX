package dev.rustforgex.launch;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.DirectoryStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Set;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/**
 * Les bibliothèques du lancement en cours (ADR-106).
 *
 * <p>Composant : C-04. Cahier des charges : PARTIE 5.4. Maturité : {@code STABLE}.
 *
 * <p>Un répertoire de bibliothèques partagé porte toutes les versions du jeu et de ses
 * chargeurs. Seul ce que ce lancement a résolu est chargeable : le classpath, le chemin
 * des modules, et les quelques dossiers de version que FML localise lui-même.
 *
 * <p>Les versions se lisent dans le nom de l'archive {@code fmlloader}, présente sur le
 * classpath. La ligne de commande n'est pas lue : elle porte le jeton de session.
 */
final class LaunchLibraries {

    private static final Pattern FML_LOADER =
            Pattern.compile("fmlloader-([0-9][0-9.]*)-([0-9][0-9.]*)\\.jar");

    private final List<Path> classPath;
    private final String minecraftVersion;
    private final String forgeVersion;

    private LaunchLibraries(List<Path> classPath, String minecraftVersion, String forgeVersion) {
        this.classPath = classPath;
        this.minecraftVersion = minecraftVersion;
        this.forgeVersion = forgeVersion;
    }

    /** Lit les propriétés de la JVM ; ne lève jamais. */
    static LaunchLibraries current() {
        Set<String> entries = new LinkedHashSet<>();
        addAll(entries, System.getProperty("legacyClassPath"));
        addFile(entries, System.getProperty("legacyClassPath.file"));
        addAll(entries, System.getProperty("java.class.path"));
        addAll(entries, System.getProperty("jdk.module.path"));

        List<Path> paths = new ArrayList<>(entries.size());
        String minecraft = null;
        String forge = null;
        for (String entry : entries) {
            Path path;
            try {
                path = Path.of(entry);
            } catch (RuntimeException e) {
                continue;
            }
            paths.add(path);
            Path name = path.getFileName();
            if (name != null && minecraft == null) {
                Matcher loader = FML_LOADER.matcher(name.toString());
                if (loader.matches()) {
                    minecraft = loader.group(1);
                    forge = loader.group(2);
                }
            }
        }
        return new LaunchLibraries(List.copyOf(paths), minecraft, forge);
    }

    private static void addAll(Set<String> entries, String joined) {
        if (joined == null) {
            return;
        }
        for (String entry : joined.split(File.pathSeparator)) {
            if (!entry.isBlank()) {
                entries.add(entry);
            }
        }
    }

    /** Un chemin par ligne, forme de {@code legacyClassPath.file}. */
    private static void addFile(Set<String> entries, String file) {
        if (file == null || file.isBlank()) {
            return;
        }
        try {
            for (String line : Files.readAllLines(Path.of(file), StandardCharsets.UTF_8)) {
                if (!line.isBlank()) {
                    entries.add(line.strip());
                }
            }
        } catch (IOException | RuntimeException e) {
            // Illisible : ces archives ne prouvent rien, ce qui écarte plus de classes.
        }
    }

    /** @return les archives et répertoires résolus pour ce lancement */
    List<Path> classPath() {
        return classPath;
    }

    /** @return {@code true} si les versions du jeu et de Forge ont été reconnues */
    boolean identified() {
        return minecraftVersion != null;
    }

    /**
     * Les dossiers du jeu de cette version sous {@code libraries}, par exemple
     * {@code net/minecraft/client/1.20.1-20230612.114412}.
     */
    List<Path> gameDirectories(Path libraries) {
        return versionDirectories(libraries.resolve("net").resolve("minecraft"),
                name -> name.equals(minecraftVersion)
                        || name.startsWith(minecraftVersion + "-"));
    }

    /** Les dossiers de Forge de cette version, par exemple {@code .../fmlcore/1.20.1-47.4.20}. */
    List<Path> forgeDirectories(Path libraries) {
        return versionDirectories(libraries.resolve("net").resolve("minecraftforge"),
                name -> name.equals(minecraftVersion + "-" + forgeVersion));
    }

    /** Parcourt {@code group/<artefact>/<version>} et retient les versions acceptées. */
    private List<Path> versionDirectories(
            Path group, java.util.function.Predicate<String> accepted) {
        List<Path> kept = new ArrayList<>();
        if (!identified() || !Files.isDirectory(group)) {
            return kept;
        }
        try (DirectoryStream<Path> artifacts = Files.newDirectoryStream(group, Files::isDirectory)) {
            for (Path artifact : artifacts) {
                try (DirectoryStream<Path> versions =
                        Files.newDirectoryStream(artifact, Files::isDirectory)) {
                    for (Path version : versions) {
                        if (accepted.test(version.getFileName().toString())) {
                            kept.add(version);
                        }
                    }
                }
            }
        } catch (IOException | RuntimeException e) {
            // Dossier illisible : ses classes passeront pour absentes.
        }
        return kept;
    }
}

package dev.rustforgex.analysis;

import cpw.mods.niofs.union.UnionFileSystemProvider;
import org.junit.jupiter.api.DisplayName;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.net.URI;
import java.nio.file.FileSystem;
import java.nio.file.FileSystems;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.spi.FileSystemProvider;
import java.util.List;
import java.util.Map;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;

/** Les fichiers derrière l'emplacement d'un module, avec les systèmes de Forge (ADR-100). */
class BackingFilesTest {

    // Le dossier reste : Windows garde ouverts les jars des unions jusqu'à la fin de la JVM.
    @TempDir(cleanup = org.junit.jupiter.api.io.CleanupMode.NEVER)
    Path temp;

    private static byte[] zip(Map<String, byte[]> files) throws IOException {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        try (ZipOutputStream out = new ZipOutputStream(bytes)) {
            for (Map.Entry<String, byte[]> file : files.entrySet()) {
                out.putNextEntry(new ZipEntry(file.getKey()));
                out.write(file.getValue());
                out.closeEntry();
            }
        }
        return bytes.toByteArray();
    }

    private Path jar(String name, Map<String, byte[]> files) throws IOException {
        return Files.write(temp.resolve(name), zip(files));
    }

    /** Le fournisseur installé, comme securejarhandler : lui seul retrouve ses URI. */
    private static FileSystem union(Path... paths) {
        UnionFileSystemProvider provider = (UnionFileSystemProvider) FileSystemProvider
                .installedProviders().stream()
                .filter(installed -> "union".equals(installed.getScheme()))
                .findFirst().orElseThrow();
        return provider.newFileSystem((entry, base) -> true, paths);
    }

    private static List<Path> real(List<Path> paths) throws IOException {
        List<Path> real = new java.util.ArrayList<>();
        for (Path path : paths) {
            real.add(path.toRealPath());
        }
        return real;
    }

    @Test
    @DisplayName("un fichier ordinaire est lui-même")
    void aRegularFileIsItself() throws Exception {
        Path jar = jar("a.jar", Map.of("a.txt", new byte[] {1}));

        assertEquals(List.of(jar), BackingFiles.of(jar));
    }

    @Test
    @DisplayName("ni un répertoire ni un fichier absent n'ont de contenu exact")
    void directoriesAndMissingPathsAreRefused() {
        assertThrows(IOException.class, () -> BackingFiles.of(temp));
        assertThrows(IOException.class, () -> BackingFiles.of(temp.resolve("absent.jar")));
    }

    @Test
    @DisplayName("une union rend tous ses fichiers, pas seulement le principal")
    void aUnionYieldsEveryBasePath() throws Exception {
        Path first = jar("first.jar", Map.of("a.txt", new byte[] {1}));
        Path second = jar("second.jar", Map.of("b.txt", new byte[] {2}));

        try (FileSystem union = union(first, second)) {
            URI location = union.getPath("/").toUri();

            // Rangés par priorité : le dernier donné masque les précédents.
            assertEquals(real(List.of(second, first)), real(BackingFiles.of(location)));
        }
    }

    @Test
    @DisplayName("une union qui contient un répertoire est refusée")
    void aUnionOverADirectoryIsRefused() throws Exception {
        Path jar = jar("with.jar", Map.of("a.txt", new byte[] {1}));
        Path directory = Files.createDirectory(temp.resolve("exploded"));

        try (FileSystem union = union(jar, directory)) {
            assertThrows(IOException.class, () -> BackingFiles.of(union.getPath("/").toUri()));
        }
    }

    @Test
    @DisplayName("un jar dans un jar remonte au fichier qui le contient")
    void aNestedJarYieldsTheOuterFile() throws Exception {
        byte[] inner = zip(Map.of("inner.txt", new byte[] {3}));
        Path outer = jar("outer.jar", Map.of("META-INF/jarjar/inner.jar", inner));

        try (FileSystem outerUnion = union(outer)) {
            Path nested = outerUnion.getPath("META-INF/jarjar/inner.jar").toAbsolutePath();
            // La forme exacte de JarInJarDependencyLocator, FML 47.
            URI jij = new URI("jij:" + nested.toUri().getRawSchemeSpecificPart()).normalize();
            try (FileSystem nestedSystem =
                    FileSystems.newFileSystem(jij, Map.of("packagePath", nested));
                    FileSystem nestedUnion = union(nestedSystem.getPath("/"))) {
                assertEquals(real(List.of(outer)),
                        real(BackingFiles.of(nestedUnion.getPath("/").toUri())));
            }
        }
    }

    @Test
    @DisplayName("un système de fichiers inconnu est refusé")
    void anUnknownFileSystemIsRefused() throws Exception {
        Path jar = jar("zipped.jar", Map.of("a.txt", new byte[] {1}));

        try (FileSystem zip = FileSystems.newFileSystem(jar, Map.of())) {
            assertThrows(IOException.class, () -> BackingFiles.of(zip.getPath("/a.txt")));
        }
    }

    @Test
    @DisplayName("le JDK est son image de modules")
    void theJdkIsItsModuleImage() throws Exception {
        assertEquals(List.of(Path.of(System.getProperty("java.home"), "lib", "modules")),
                BackingFiles.of(URI.create("jrt:/java.base")));
    }
}

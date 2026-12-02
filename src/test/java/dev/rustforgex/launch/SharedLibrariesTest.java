package dev.rustforgex.launch;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.DisplayName;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;
import org.objectweb.asm.ClassWriter;
import org.objectweb.asm.Opcodes;

import java.io.IOException;
import java.io.OutputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Set;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;

/**
 * Les bibliothèques d'un client lancé hors de {@code <gameDir>/libraries}.
 *
 * <p>Composant : C-04. Cahier des charges : PARTIE 5.4. Origine : premier essai dans un
 * vrai modpack (2026-12-02), où aucune classe de Minecraft n'était ciblée.
 *
 * <p>CurseForge range les bibliothèques et le jeu dans un répertoire partagé que la JVM
 * reçoit par {@code -DlibraryDirectory}. Le scanner ne lisait que le répertoire de jeu :
 * le jar de Minecraft n'était jamais énuméré.
 */
class SharedLibrariesTest {

    private static final String PROPERTY = "libraryDirectory";
    private static final String GAME_CLASS = "net/minecraft/world/level/Thing";

    @AfterEach
    void clearProperty() {
        System.clearProperty(PROPERTY);
    }

    @Test
    @DisplayName("Le répertoire partagé s'ajoute à celui de l'instance")
    void sharedDirectoryIsListedAfterTheInstanceOne(@TempDir Path root) {
        Path game = root.resolve("instance");
        Path shared = root.resolve("Install").resolve("libraries");
        System.setProperty(PROPERTY, shared.toString());

        assertEquals(List.of(game.resolve("libraries"), shared),
                TargetScanner.librariesRoots(game));
    }

    @Test
    @DisplayName("Sans propriété, seul le répertoire de l'instance est lu")
    void withoutTheProperty(@TempDir Path root) {
        assertEquals(List.of(root.resolve("libraries")),
                TargetScanner.librariesRoots(root));
    }

    @Test
    @DisplayName("Une classe du jeu rangée dans le répertoire partagé est ciblée")
    void aGameClassInTheSharedDirectoryIsTargeted(@TempDir Path root) throws IOException {
        Path game = Files.createDirectories(root.resolve("instance"));
        Path jarDir = Files.createDirectories(root.resolve("Install").resolve("libraries")
                .resolve("net").resolve("minecraft").resolve("client").resolve("1.20.1"));
        writeJar(jarDir.resolve("client-srg.jar"), GAME_CLASS);

        Set<String> without = TargetScanner.scan(game, false);
        assertFalse(without.contains(GAME_CLASS),
                "sans répertoire partagé, rien du jeu n'est vu : c'était le défaut");

        System.setProperty(PROPERTY, root.resolve("Install").resolve("libraries").toString());
        Set<String> with = TargetScanner.scan(game, false);
        assertTrue(with.contains(GAME_CLASS));
    }

    private static void writeJar(Path jar, String internalName) throws IOException {
        ClassWriter writer = new ClassWriter(0);
        writer.visit(Opcodes.V17, Opcodes.ACC_PUBLIC, internalName, null,
                "java/lang/Object", null);
        writer.visitEnd();
        try (OutputStream out = Files.newOutputStream(jar);
                ZipOutputStream zip = new ZipOutputStream(out)) {
            zip.putNextEntry(new ZipEntry(internalName + ".class"));
            zip.write(writer.toByteArray());
            zip.closeEntry();
        }
    }
}

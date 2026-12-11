package dev.rustforgex.launch;

import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.DisplayName;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;
import org.objectweb.asm.ClassWriter;
import org.objectweb.asm.Opcodes;

import java.io.File;
import java.io.IOException;
import java.io.OutputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Set;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;

/**
 * L'univers des types d'un lancement (ADR-106).
 *
 * <p>Composant : C-04. Cahier des charges : PARTIE 5.4. Un répertoire de bibliothèques
 * partagé (CurseForge, lanceur officiel) porte toutes les versions du jeu et de ses
 * chargeurs. Un type qui n'existe que dans une autre version n'est pas chargeable ici.
 */
class LaunchUniverseTest {

    private static final String LIBRARY_DIRECTORY = "libraryDirectory";
    private static final String CLASS_PATH = "java.class.path";
    private static final String MOD = "org/example/mod/";

    private final String classPath = System.getProperty(CLASS_PATH);

    @AfterEach
    void restoreProperties() {
        System.clearProperty(LIBRARY_DIRECTORY);
        System.setProperty(CLASS_PATH, classPath);
    }

    @Test
    @DisplayName("Les types des autres versions du répertoire partagé sont tenus pour absents")
    void otherVersionsAreNotPartOfTheUniverse(@TempDir Path root) throws IOException {
        Path shared = sharedLibraries(root);
        Path library = jar(root.resolve("cp/lib.jar"), "org/example/lib/Library");
        Path loader = shared.resolve(
                "net/minecraftforge/fmlloader/1.20.1-47.4.20/fmlloader-1.20.1-47.4.20.jar");
        jar(loader, "net/minecraftforge/fml/Loader");
        Path game = gameWithMod(root);
        System.setProperty(LIBRARY_DIRECTORY, shared.toString());
        System.setProperty(CLASS_PATH, library + File.pathSeparator + loader);

        Set<String> targets = TargetScanner.scan(game, false);

        assertTrue(targets.contains(MOD + "UsesGame"), "le jeu de cette version existe");
        assertTrue(targets.contains(MOD + "UsesForge"), "le Forge de cette version existe");
        assertTrue(targets.contains(MOD + "UsesLibrary"), "le classpath existe");
        assertFalse(targets.contains(MOD + "UsesFabric"),
                "une bibliothèque hors du classpath n'est pas chargeable");
        assertFalse(targets.contains(MOD + "UsesNewerGame"));
        assertFalse(targets.contains(MOD + "UsesNewerForge"));
        assertFalse(targets.contains("net/minecraft/world/level/Newer"),
                "une classe d'une autre version du jeu n'est pas une cible");
    }

    @Test
    @DisplayName("Version du lancement inconnue : le répertoire partagé ne prouve rien")
    void anUnknownLaunchTrustsOnlyTheClassPath(@TempDir Path root) throws IOException {
        Path shared = sharedLibraries(root);
        Path library = jar(root.resolve("cp/lib.jar"), "org/example/lib/Library");
        Path game = gameWithMod(root);
        System.setProperty(LIBRARY_DIRECTORY, shared.toString());
        System.setProperty(CLASS_PATH, library.toString());

        Set<String> targets = TargetScanner.scan(game, false);

        assertTrue(targets.contains(MOD + "UsesLibrary"));
        assertFalse(targets.contains(MOD + "UsesGame"));
        assertFalse(targets.contains(MOD + "UsesFabric"));
    }

    @Test
    @DisplayName("Le jar factice de l'installeur n'est pas une archive : rien à y lire ni à dire")
    void theInstallerDummyJarIsNotAnArchive(@TempDir Path root) throws IOException {
        Path dummy = Files.writeString(root.resolve("forge.jar"), "Dummy File");
        Path real = jar(root.resolve("real.jar"), "org/example/lib/Library");

        assertTrue(TargetScanner.tooSmallForAnArchive(dummy));
        assertFalse(TargetScanner.tooSmallForAnArchive(real));
    }

    @Test
    @DisplayName("Client : les classes de Forge de cette version sont ciblées, pas son chargeur")
    void theForgeUniversalJarOfThisLaunchIsTargeted(@TempDir Path root) throws IOException {
        Path shared = sharedLibraries(root);
        Path loader = shared.resolve(
                "net/minecraftforge/fmlloader/1.20.1-47.4.20/fmlloader-1.20.1-47.4.20.jar");
        jar(loader, "net/minecraftforge/fml/Loader");
        System.setProperty(LIBRARY_DIRECTORY, shared.toString());
        System.setProperty(CLASS_PATH, loader.toString());

        Set<String> targets = TargetScanner.scan(gameWithMod(root), false);

        assertTrue(targets.contains("net/minecraftforge/common/Hook"));
        assertFalse(targets.contains("net/minecraftforge/common/NewHook"), "autre version");
        assertFalse(targets.contains("net/minecraftforge/fml/Loader"),
                "le chargeur n'est pas dans la couche du jeu");
    }

    /** Deux versions du jeu et de Forge, et une bibliothèque d'un autre chargeur. */
    private static Path sharedLibraries(Path root) throws IOException {
        Path shared = root.resolve("Install/libraries");
        jar(shared.resolve("net/minecraft/client/1.20.1-20230612.114412/client-srg.jar"),
                "net/minecraft/world/level/Thing");
        jar(shared.resolve("net/minecraft/client/1.21.1/client.jar"),
                "net/minecraft/world/level/Newer");
        jar(shared.resolve("net/minecraftforge/forge/1.20.1-47.4.20/forge-universal.jar"),
                "net/minecraftforge/common/Hook");
        jar(shared.resolve("net/minecraftforge/forge/1.21.1-52.1.0/forge-universal.jar"),
                "net/minecraftforge/common/NewHook");
        jar(shared.resolve("net/fabricmc/fabric-loader/0.16.0/fabric-loader.jar"),
                "net/fabricmc/loader/api/Api");
        return shared;
    }

    /** Un mod dont chaque classe hérite d'un type d'une provenance différente. */
    private static Path gameWithMod(Path root) throws IOException {
        Path game = Files.createDirectories(root.resolve("instance"));
        Map<String, String> classes = new LinkedHashMap<>();
        classes.put(MOD + "UsesGame", "net/minecraft/world/level/Thing");
        classes.put(MOD + "UsesForge", "net/minecraftforge/common/Hook");
        classes.put(MOD + "UsesLibrary", "org/example/lib/Library");
        classes.put(MOD + "UsesFabric", "net/fabricmc/loader/api/Api");
        classes.put(MOD + "UsesNewerGame", "net/minecraft/world/level/Newer");
        classes.put(MOD + "UsesNewerForge", "net/minecraftforge/common/NewHook");
        jar(game.resolve("mods/mod.jar"), classes);
        return game;
    }

    private static Path jar(Path path, String internalName) throws IOException {
        return jar(path, Map.of(internalName, "java/lang/Object"));
    }

    private static Path jar(Path path, Map<String, String> classesAndParents) throws IOException {
        Files.createDirectories(path.getParent());
        try (OutputStream out = Files.newOutputStream(path);
                ZipOutputStream zip = new ZipOutputStream(out)) {
            for (Map.Entry<String, String> entry : classesAndParents.entrySet()) {
                ClassWriter writer = new ClassWriter(0);
                writer.visit(Opcodes.V17, Opcodes.ACC_PUBLIC, entry.getKey(), null,
                        entry.getValue(), null);
                writer.visitEnd();
                zip.putNextEntry(new ZipEntry(entry.getKey() + ".class"));
                zip.write(writer.toByteArray());
                zip.closeEntry();
            }
        }
        return path;
    }
}

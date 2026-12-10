package dev.rustforgex.launch;

import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.DisplayName;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;
import org.objectweb.asm.ClassWriter;
import org.objectweb.asm.Opcodes;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Set;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;

/**
 * Les classes qu'un coremod désigne ne sont pas sondées (ADR-106).
 *
 * <p>Composant : C-04. Cahier des charges : PARTIE 5.4. Invariant : INV-12.
 */
class CoremodTargetsTest {

    private static final String PROPERTY = "legacyClassPath";
    private static final String BY_NAME = "net/minecraft/world/Dotted";
    private static final String BY_CLASS = "net/minecraft/world/Slashed";
    private static final String BY_NESTED = "net/minecraft/world/Nested";
    private static final String UNTOUCHED = "net/minecraft/world/Untouched";

    @AfterEach
    void clearProperty() {
        System.clearProperty(PROPERTY);
    }

    @Test
    @DisplayName("Les cibles des scripts de coremods, imbriqués compris, sont protégées")
    void coremodTargetsAreNotProbed(@TempDir Path root) throws IOException {
        Path game = Files.createDirectories(root.resolve("instance"));
        Path platform = root.resolve("minecraft.jar");
        Map<String, byte[]> classes = new LinkedHashMap<>();
        for (String name : new String[] {BY_NAME, BY_CLASS, BY_NESTED, UNTOUCHED}) {
            classes.put(name + ".class", emptyClass(name));
        }
        Files.write(platform, zip(classes));

        Map<String, byte[]> inner = new LinkedHashMap<>();
        inner.put("scripts/inner.js", text("var t = { 'type': 'CLASS', 'name': '"
                + BY_NESTED.replace('/', '.') + "' };"));
        inner.put("META-INF/coremods.json", text("{\"inner\": \"scripts/inner.js\"}"));
        Map<String, byte[]> mod = new LinkedHashMap<>();
        mod.put("META-INF/coremods.json", text("{\n  \"patch\": \"scripts/patch.js\"\n}"));
        mod.put("scripts/patch.js", text("target: { 'name': \"" + BY_NAME.replace('/', '.')
                + "\" }, other: { 'class': '" + BY_CLASS + "', 'methodDesc': '()V' }"));
        mod.put("META-INF/jarjar/lib.jar", zip(inner));
        Files.createDirectories(game.resolve("mods"));
        Files.write(game.resolve("mods/mod.jar"), zip(mod));
        System.setProperty(PROPERTY, platform.toString());

        Set<String> targets = TargetScanner.scan(game, false);

        assertTrue(targets.contains(UNTOUCHED));
        assertFalse(targets.contains(BY_NAME), "nom pointé d'un script");
        assertFalse(targets.contains(BY_CLASS), "nom interne d'un script");
        assertFalse(targets.contains(BY_NESTED), "coremod d'une archive imbriquée");
    }

    private static byte[] text(String content) {
        return content.getBytes(StandardCharsets.UTF_8);
    }

    private static byte[] emptyClass(String name) {
        ClassWriter writer = new ClassWriter(0);
        writer.visit(Opcodes.V17, Opcodes.ACC_PUBLIC, name, null, "java/lang/Object", null);
        writer.visitEnd();
        return writer.toByteArray();
    }

    private static byte[] zip(Map<String, byte[]> entries) throws IOException {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        try (OutputStream out = bytes; ZipOutputStream zip = new ZipOutputStream(out)) {
            for (Map.Entry<String, byte[]> entry : entries.entrySet()) {
                zip.putNextEntry(new ZipEntry(entry.getKey()));
                zip.write(entry.getValue());
                zip.closeEntry();
            }
        }
        return bytes.toByteArray();
    }
}

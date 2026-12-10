package dev.rustforgex.launch;

import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.DisplayName;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;
import org.objectweb.asm.AnnotationVisitor;
import org.objectweb.asm.ClassWriter;
import org.objectweb.asm.Opcodes;

import java.io.IOException;
import java.io.OutputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Set;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;

/**
 * Le code de plateforme propre au client n'est pas ciblé sur un serveur dédié (ADR-106).
 *
 * <p>Composant : C-04. Cahier des charges : PARTIE 5.4 et ADR-019.
 */
class PlatformSideTest {

    private static final String PROPERTY = "legacyClassPath";
    private static final String CLIENT_PACKAGE = "net/minecraftforge/client/Overlay";
    private static final String CLIENT_ONLY = "net/minecraftforge/common/ClientThing";
    private static final String COMMON = "net/minecraftforge/common/Network";

    @AfterEach
    void clearProperty() {
        System.clearProperty(PROPERTY);
    }

    @Test
    @DisplayName("Serveur dédié : paquet client de Forge et classes @OnlyIn(CLIENT) écartés")
    void clientPlatformCodeIsNotTargetedOnAServer(@TempDir Path root) throws IOException {
        Path forge = root.resolve("forge.jar");
        try (OutputStream out = Files.newOutputStream(forge);
                ZipOutputStream zip = new ZipOutputStream(out)) {
            put(zip, CLIENT_PACKAGE, null, null);
            put(zip, CLIENT_ONLY, "CLIENT", null);
            // Une classe commune qui référence le client reste ciblée (ADR-106).
            put(zip, COMMON, null, "net/minecraft/client/Minecraft");
        }
        System.setProperty(PROPERTY, forge.toString());

        Set<String> server = TargetScanner.scan(root, true);
        assertFalse(server.contains(CLIENT_PACKAGE));
        assertFalse(server.contains(CLIENT_ONLY));
        assertTrue(server.contains(COMMON));

        Set<String> client = TargetScanner.scan(root, false);
        assertTrue(client.contains(CLIENT_PACKAGE));
        assertTrue(client.contains(CLIENT_ONLY));
        assertTrue(client.contains(COMMON));
    }

    private static void put(ZipOutputStream zip, String name, String dist, String field)
            throws IOException {
        ClassWriter writer = new ClassWriter(0);
        writer.visit(Opcodes.V17, Opcodes.ACC_PUBLIC, name, null, "java/lang/Object", null);
        if (dist != null) {
            AnnotationVisitor onlyIn = writer.visitAnnotation(
                    "Lnet/minecraftforge/api/distmarker/OnlyIn;", true);
            onlyIn.visitEnum("value", "Lnet/minecraftforge/api/distmarker/Dist;", dist);
            onlyIn.visitEnd();
        }
        if (field != null) {
            writer.visitField(Opcodes.ACC_PUBLIC, "client", "L" + field + ";", null, null)
                    .visitEnd();
        }
        writer.visitEnd();
        zip.putNextEntry(new ZipEntry(name + ".class"));
        zip.write(writer.toByteArray());
        zip.closeEntry();
    }
}

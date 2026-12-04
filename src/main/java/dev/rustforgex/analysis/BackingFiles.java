package dev.rustforgex.analysis;

import java.io.IOException;
import java.lang.reflect.Field;
import java.net.URI;
import java.nio.file.FileSystem;
import java.nio.file.FileSystems;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;

/**
 * Les fichiers dont le contenu fait celui d'un module (C-07, ADR-100). Maturité :
 * {@code EXPERIMENTAL}.
 *
 * <p>Forge sert la plupart des modules par un système de fichiers à lui : une union de
 * plusieurs archives (securejarhandler), ou un jar lu dans un autre jar (JarJarFileSystems).
 * La liste complète des chemins d'une union n'est dans aucune API publique ; elle est lue
 * dans son champ privé {@code basepaths}, par {@code sun.misc.Unsafe}, la réflexion
 * ordinaire étant refusée entre ces modules (accord de Killian, ADR-100). Rien n'y est
 * écrit.
 *
 * <p>Tout ce qui n'est pas reconnu avec certitude lève : sans la liste exacte, aucune
 * empreinte n'est calculée (UNKNOWN = CONSERVATIVE).
 */
final class BackingFiles {

    private static final String UNION = "cpw.mods.niofs.union.UnionFileSystem";
    private static final String NESTED = "net.minecraftforge.jarjar.nio.pathfs.PathFileSystem";

    /** Emboîtements suivis au plus. */
    private static final int MAX_DEPTH = 8;

    private BackingFiles() {
        throw new AssertionError("classe utilitaire, non instanciable");
    }

    /**
     * @param location emplacement d'un module
     * @return les fichiers ordinaires dont il tient son contenu, dans l'ordre du chargeur
     * @throws IOException si l'un d'eux ne peut être désigné avec certitude
     */
    static List<Path> of(URI location) throws IOException {
        if ("jrt".equals(location.getScheme())) {
            return of(Path.of(System.getProperty("java.home"), "lib", "modules"));
        }
        Path path;
        try {
            path = Path.of(location);
        } catch (RuntimeException e) {
            throw new IOException("emplacement « " + location.getScheme() + " » illisible", e);
        }
        return of(path);
    }

    static List<Path> of(Path path) throws IOException {
        List<Path> files = new ArrayList<>();
        collect(path, files, 0);
        return files;
    }

    private static void collect(Path path, List<Path> files, int depth) throws IOException {
        if (depth > MAX_DEPTH) {
            throw new IOException("trop d'archives emboîtées");
        }
        FileSystem system = path.getFileSystem();
        if (system == FileSystems.getDefault()) {
            if (!Files.isRegularFile(path)) {
                throw new IOException("ni une archive ni un fichier : " + path.getFileName());
            }
            files.add(path);
            return;
        }
        String type = system.getClass().getName();
        if (UNION.equals(type)) {
            List<?> bases = basePaths(system);
            if (bases.isEmpty()) {
                throw new IOException("union sans aucun chemin");
            }
            for (Object base : bases) {
                if (!(base instanceof Path nested)) {
                    throw new IOException("union au contenu inattendu");
                }
                collect(nested, files, depth + 1);
            }
        } else if (NESTED.equals(type)) {
            collect(target(system), files, depth + 1);
        } else {
            throw new IOException("système de fichiers inconnu : " + type);
        }
    }

    private static List<?> basePaths(FileSystem union) throws IOException {
        try {
            Field theUnsafe = sun.misc.Unsafe.class.getDeclaredField("theUnsafe");
            theUnsafe.setAccessible(true);
            sun.misc.Unsafe unsafe = (sun.misc.Unsafe) theUnsafe.get(null);
            Field field = union.getClass().getDeclaredField("basepaths");
            Object value = unsafe.getObject(union, unsafe.objectFieldOffset(field));
            if (value instanceof List<?> list) {
                return list;
            }
            throw new IOException("liste des chemins d'une union introuvable");
        } catch (ReflectiveOperationException | RuntimeException | LinkageError e) {
            throw new IOException("liste des chemins d'une union illisible : " + e, e);
        }
    }

    /** {@code PathFileSystem.getTarget()}, public : le jar lu dans un autre système. */
    private static Path target(FileSystem nested) throws IOException {
        try {
            Object value = nested.getClass().getMethod("getTarget").invoke(nested);
            if (value instanceof Path path) {
                return path;
            }
            throw new IOException("jar emboîté sans cible");
        } catch (ReflectiveOperationException | RuntimeException | LinkageError e) {
            throw new IOException("cible d'un jar emboîté illisible : " + e, e);
        }
    }
}

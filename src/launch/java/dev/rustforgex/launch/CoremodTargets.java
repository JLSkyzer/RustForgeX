package dev.rustforgex.launch;

import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.HashMap;
import java.util.Map;
import java.util.Set;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;

/**
 * Les classes que les coremods d'une archive désignent (ADR-106).
 *
 * <p>Composant : C-04. Cahier des charges : PARTIE 5.4. Maturité : {@code STABLE}.
 *
 * <p>Un coremod Forge est un script qui réécrit des classes nommées dans son code. Sans
 * l'exécuter, on retient toute chaîne littérale qui a la forme d'un nom de classe : une
 * classe citée sans être visée perd sa sonde, ce qui ne coûte que de la mesure. Un nom
 * composé à l'exécution reste invisible.
 */
final class CoremodTargets {

    private static final Logger LOGGER = LoggerFactory.getLogger("rustforgex-launch");

    /** Liste des scripts d'une archive. */
    static final String DECLARATION = "META-INF/coremods.json";

    private static final Pattern SCRIPT_PATH = Pattern.compile("\"([^\"]+\\.js)\"");

    /** Chaîne littérale entière formée de segments séparés par des points ou des barres. */
    private static final Pattern CLASS_LITERAL =
            Pattern.compile("[\"']((?:[\\w$]+[./])+[\\w$]+)[\"']");

    private CoremodTargets() {
        throw new AssertionError("classe utilitaire, non instanciable");
    }

    /** Ajoute les classes citées par les coremods d'une archive de {@code mods}. */
    static void collect(ZipFile zip, Set<String> targets) {
        ZipEntry declaration = zip.getEntry(DECLARATION);
        if (declaration == null) {
            return;
        }
        try {
            Matcher scripts = SCRIPT_PATH.matcher(read(zip, declaration));
            while (scripts.find()) {
                ZipEntry script = zip.getEntry(scripts.group(1));
                if (script != null) {
                    addNames(read(zip, script), targets);
                }
            }
        } catch (IOException | RuntimeException e) {
            LOGGER.warn("Coremods de {} illisibles : les cibles de leurs scripts ne sont "
                    + "pas protégées.", zip.getName());
        }
    }

    private static String read(ZipFile zip, ZipEntry entry) throws IOException {
        try (InputStream stream = zip.getInputStream(entry)) {
            return new String(stream.readAllBytes(), StandardCharsets.UTF_8);
        }
    }

    private static void addNames(String script, Set<String> targets) {
        Matcher literal = CLASS_LITERAL.matcher(script);
        while (literal.find()) {
            targets.add(literal.group(1).replace('.', '/'));
        }
    }

    /**
     * Une archive imbriquée se lit en un seul passage, dans l'ordre de ses entrées : la
     * déclaration peut suivre les scripts, qui sont donc gardés jusqu'à la fin.
     */
    static final class Nested {

        private final Map<String, String> scripts = new HashMap<>();
        private String declaration;

        /** Retient l'entrée courante de {@code archive} si elle concerne les coremods. */
        void offer(String name, InputStream archive) throws IOException {
            if (DECLARATION.equals(name)) {
                declaration = new String(archive.readAllBytes(), StandardCharsets.UTF_8);
            } else if (name.endsWith(".js")) {
                scripts.put(name, new String(archive.readAllBytes(), StandardCharsets.UTF_8));
            }
        }

        /** Ajoute les classes citées par les scripts déclarés. */
        void addTo(Set<String> targets) {
            if (declaration == null) {
                return;
            }
            Matcher paths = SCRIPT_PATH.matcher(declaration);
            while (paths.find()) {
                String script = scripts.get(paths.group(1));
                if (script != null) {
                    addNames(script, targets);
                }
            }
        }
    }
}

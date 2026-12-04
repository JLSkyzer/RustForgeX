import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import jdk.jfr.consumer.RecordedEvent;
import jdk.jfr.consumer.RecordedFrame;
import jdk.jfr.consumer.RecordedStackTrace;
import jdk.jfr.consumer.RecordedThread;
import jdk.jfr.consumer.RecordingFile;

/**
 * Répartit les échantillons processeur d'un enregistrement Flight Recorder de la génération de
 * monde : quelle part revient au calcul pur de bruit, le seul qu'un noyau natif pourrait
 * reprendre (voie A, ADR-082).
 *
 * <p>Usage : {@code java tools/essai-client/AnalyserJfr.java essai.jfr [préfixe...]}. Pour
 * chaque préfixe de classe donné, il compte les échantillons dont la pile le traverse (part
 * inclusive) et nomme les premiers appelants situés hors de lui.
 *
 * <p>Un échantillon est « de génération » si sa pile passe par {@code levelgen} ou par
 * {@code ChunkStatus}. Sa famille est celle de la première classe reconnue en partant de la
 * feuille : les utilitaires ({@code java.*}, {@code Mth}, collections) sont ainsi comptés à
 * leur appelant.
 */
public final class AnalyserJfr {

    private static final String LEVELGEN = "net.minecraft.world.level.levelgen.";

    /** Préfixe de classe vers famille ; le premier qui correspond l'emporte. */
    private static final Map<String, String> FAMILLES = new LinkedHashMap<>();

    static {
        FAMILLES.put(LEVELGEN + "synth.", "bruit (synth)");
        FAMILLES.put(LEVELGEN + "DensityFunction", "fonctions de densité");
        FAMILLES.put(LEVELGEN + "NoiseRouter", "fonctions de densité");
        FAMILLES.put(LEVELGEN + "NoiseChunk", "interpolation (NoiseChunk)");
        FAMILLES.put(LEVELGEN + "Aquifer", "aquifères");
        FAMILLES.put("org.codeberg.zenxarch.fastnoise.", "zfastnoise");
        FAMILLES.put(LEVELGEN + "Surface", "règles de surface");
        FAMILLES.put(LEVELGEN + "feature.", "éléments (features)");
        FAMILLES.put(LEVELGEN + "structure.", "structures");
        FAMILLES.put(LEVELGEN + "placement.", "éléments (features)");
        FAMILLES.put(LEVELGEN + "carver.", "creusement");
        FAMILLES.put("net.minecraft.world.level.biome.", "biomes");
        FAMILLES.put("net.minecraft.world.level.lighting.", "lumière");
        FAMILLES.put("net.minecraft.world.level.chunk.", "stockage des chunks");
        FAMILLES.put(LEVELGEN, "autre levelgen");
    }

    private AnalyserJfr() {
    }

    public static void main(String[] args) throws Exception {
        Map<String, Long> fils = new HashMap<>();
        Map<String, Long> familles = new HashMap<>();
        Map<String, Long> feuilles = new HashMap<>();
        long total = 0;
        long generation = 0;
        long tronquees = 0;
        long[] traversees = new long[args.length];
        List<Map<String, Long>> appelants = new ArrayList<>();
        for (int i = 0; i < args.length; i++) {
            appelants.add(new HashMap<>());
        }
        try (RecordingFile fichier = new RecordingFile(Path.of(args[0]))) {
            while (fichier.hasMoreEvents()) {
                RecordedEvent evenement = fichier.readEvent();
                if (!evenement.getEventType().getName().equals("jdk.ExecutionSample")) {
                    continue;
                }
                RecordedStackTrace pile = evenement.getStackTrace();
                if (pile == null || pile.getFrames().isEmpty()) {
                    continue;
                }
                total++;
                List<String> classes = new ArrayList<>();
                List<String> methodes = new ArrayList<>();
                for (RecordedFrame trame : pile.getFrames()) {
                    String classe = trame.getMethod().getType().getName();
                    classes.add(classe);
                    methodes.add(classe + "#" + trame.getMethod().getName());
                }
                if (!estDeGeneration(classes)) {
                    continue;
                }
                generation++;
                if (pile.isTruncated()) {
                    tronquees++;
                }
                RecordedThread fil = evenement.getThread("sampledThread");
                String nom = fil == null || fil.getJavaName() == null ? "?" : fil.getJavaName();
                fils.merge(nom.replaceAll("[0-9]+", "N"), 1L, Long::sum);
                familles.merge(famille(classes), 1L, Long::sum);
                feuilles.merge(methodes.get(0), 1L, Long::sum);
                for (int i = 1; i < args.length; i++) {
                    int dernier = -1;
                    for (int t = 0; t < classes.size(); t++) {
                        if (classes.get(t).startsWith(args[i])) {
                            dernier = t;
                        }
                    }
                    if (dernier >= 0) {
                        traversees[i]++;
                        String appelant = dernier + 1 < methodes.size() ? methodes.get(dernier + 1) : "?";
                        appelants.get(i).merge(appelant, 1L, Long::sum);
                    }
                }
            }
        }
        System.out.println("échantillons Java : " + total + ", dont génération : " + generation
                + " (piles tronquées : " + tronquees + ")");
        afficher("Fils de la génération", fils, generation, 8);
        afficher("Familles", familles, generation, 20);
        afficher("Méthodes en tête de pile", feuilles, generation, 30);
        for (int i = 1; i < args.length; i++) {
            afficher("Pile traversant " + args[i] + " : " + traversees[i] + " échantillons, "
                    + String.format("%.1f %%", 100.0 * traversees[i] / Math.max(1, generation))
                    + " ; appelants", appelants.get(i), generation, 6);
        }
    }

    private static boolean estDeGeneration(List<String> classes) {
        for (String classe : classes) {
            if (classe.startsWith(LEVELGEN)
                    || classe.startsWith("net.minecraft.world.level.chunk.ChunkStatus")) {
                return true;
            }
        }
        return false;
    }

    private static String famille(List<String> classes) {
        for (String classe : classes) {
            for (Map.Entry<String, String> entree : FAMILLES.entrySet()) {
                if (classe.startsWith(entree.getKey())) {
                    return entree.getValue();
                }
            }
        }
        return "autre";
    }

    private static void afficher(String titre, Map<String, Long> comptes, long total, int limite) {
        System.out.println();
        System.out.println(titre);
        comptes.entrySet().stream()
                .sorted((a, b) -> Long.compare(b.getValue(), a.getValue()))
                .limit(limite)
                .forEach(e -> System.out.printf("  %6d  %5.1f %%  %s%n",
                        e.getValue(), 100.0 * e.getValue() / Math.max(1, total), e.getKey()));
    }
}

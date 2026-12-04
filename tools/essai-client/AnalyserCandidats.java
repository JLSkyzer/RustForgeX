import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.time.LocalTime;
import java.time.ZoneId;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeSet;
import jdk.jfr.consumer.RecordedEvent;
import jdk.jfr.consumer.RecordedFrame;
import jdk.jfr.consumer.RecordedStackTrace;
import jdk.jfr.consumer.RecordedThread;
import jdk.jfr.consumer.RecordingFile;

/**
 * Cherche, dans un enregistrement Flight Recorder du jeu, le code chaud qu'un noyau pourrait
 * reprendre (voie A, ADR-082) : par groupe de piles (serveur, rendu, génération, autres), les méthodes en tête de pile (temps propre)
 * et les méthodes les plus traversées (temps inclus), avec la classe de chacune.
 *
 * <p>Ce relevé ne juge ni la pureté ni les mixins : il nomme des candidates. La liste complète
 * des classes citées est écrite à part, pour la croiser avec les cibles de mixins.
 *
 * <p>Usage : {@code java AnalyserCandidats.java essai.jfr classes.txt [HH:MM:SS]} ; avec une
 * heure locale, seuls les échantillons postérieurs comptent (le démarrage du jeu est écarté).
 * Les arguments suivants sont des extraits de noms de méthodes : pour les échantillons dont la
 * tête de pile les contient, les chaînes d'appelants sont comptées.
 */
public final class AnalyserCandidats {

    private static final int LIGNES = 45;

    private static final int PROFONDEUR = 4;

    private static final class Groupe {
        long total;
        final Map<String, Long> propre = new HashMap<>();
        final Map<String, Long> inclus = new HashMap<>();
        final Map<String, Long> classesPropres = new HashMap<>();
    }

    private AnalyserCandidats() {
    }

    public static void main(String[] args) throws Exception {
        LocalTime depuis = args.length > 2 ? LocalTime.parse(args[2]) : null;
        Map<String, Groupe> groupes = new LinkedHashMap<>();
        for (String nom : new String[] {"fil du serveur", "fil de rendu", "génération", "autres"}) {
            groupes.put(nom, new Groupe());
        }
        Set<String> classes = new TreeSet<>();
        Map<String, Long> fils = new HashMap<>();
        String[] suivies = args.length > 3 ? java.util.Arrays.copyOfRange(args, 3, args.length) : new String[0];
        List<Map<String, Long>> chaines = new ArrayList<>();
        for (int i = 0; i < suivies.length; i++) {
            chaines.add(new HashMap<>());
        }
        Instant premier = null;
        Instant dernier = null;
        try (RecordingFile fichier = new RecordingFile(Path.of(args[0]))) {
            while (fichier.hasMoreEvents()) {
                RecordedEvent evenement = fichier.readEvent();
                if (!evenement.getEventType().getName().equals("jdk.ExecutionSample")) {
                    continue;
                }
                Instant quand = evenement.getStartTime();
                if (depuis != null
                        && quand.atZone(ZoneId.systemDefault()).toLocalTime().isBefore(depuis)) {
                    continue;
                }
                RecordedStackTrace pile = evenement.getStackTrace();
                if (pile == null || pile.getFrames().isEmpty()) {
                    continue;
                }
                premier = premier == null || quand.isBefore(premier) ? quand : premier;
                dernier = dernier == null || quand.isAfter(dernier) ? quand : dernier;
                RecordedThread fil = evenement.getThread("sampledThread");
                String nomFil = fil == null || fil.getJavaName() == null ? "" : fil.getJavaName();
                fils.merge(nomFil, 1L, Long::sum);
                Groupe groupe = groupes.get(groupeDe(nomFil, pile));
                groupe.total++;
                RecordedFrame tete = pile.getFrames().get(0);
                String nomTete = tete.getMethod().getType().getName() + "#" + tete.getMethod().getName();
                for (int i = 0; i < suivies.length; i++) {
                    if (nomTete.contains(suivies[i])) {
                        chaines.get(i).merge(appelants(pile), 1L, Long::sum);
                    }
                }
                Set<String> vues = new HashSet<>();
                boolean feuille = true;
                for (RecordedFrame trame : pile.getFrames()) {
                    String classe = trame.getMethod().getType().getName();
                    String methode = classe + "#" + trame.getMethod().getName();
                    classes.add(classe);
                    if (feuille) {
                        groupe.propre.merge(methode, 1L, Long::sum);
                        groupe.classesPropres.merge(classe, 1L, Long::sum);
                        feuille = false;
                    }
                    if (vues.add(methode)) {
                        groupe.inclus.merge(methode, 1L, Long::sum);
                    }
                }
            }
        }
        System.out.println("fenêtre : " + premier + " .. " + dernier);
        afficher("fils les plus échantillonnés", fils,
                fils.values().stream().mapToLong(Long::longValue).sum());
        for (Map.Entry<String, Groupe> entree : groupes.entrySet()) {
            Groupe g = entree.getValue();
            System.out.println();
            System.out.println("=== " + entree.getKey() + " : " + g.total + " échantillons");
            if (g.total == 0) {
                continue;
            }
            afficher("temps propre, par méthode", g.propre, g.total);
            afficher("temps propre, par classe", g.classesPropres, g.total);
            afficher("temps inclus, par méthode (moins de 90 %)", sansLesRacines(g), g.total);
        }
        for (int i = 0; i < suivies.length; i++) {
            System.out.println();
            System.out.println("=== appelants des piles en tête sur " + suivies[i]);
            afficher("chaîne des " + PROFONDEUR + " premiers appelants hors bibliothèques", chaines.get(i),
                    chaines.get(i).values().stream().mapToLong(Long::longValue).sum());
        }
        Files.write(Path.of(args[1]), classes);
    }

    /**
     * Un fil est reconnu par ce qu'il exécute autant que par son nom : un mod peut faire
     * tourner les mondes sur ses propres fils, ou renommer ceux du jeu.
     */
    private static String groupeDe(String fil, RecordedStackTrace pile) {
        if (fil.startsWith("Worker-Main")) {
            return "génération";
        }
        for (RecordedFrame trame : pile.getFrames()) {
            String classe = trame.getMethod().getType().getName();
            if (classe.equals("net.minecraft.client.Minecraft")) {
                return "fil de rendu";
            }
            if (classe.equals("net.minecraft.server.level.ServerLevel")
                    || classe.equals("net.minecraft.server.MinecraftServer")) {
                return "fil du serveur";
            }
        }
        return fil.equals("Server thread") ? "fil du serveur" : "autres";
    }

    private static String appelants(RecordedStackTrace pile) {
        StringBuilder chaine = new StringBuilder();
        int vus = 0;
        List<RecordedFrame> trames = pile.getFrames();
        for (int i = 1; i < trames.size() && vus < PROFONDEUR; i++) {
            String classe = trames.get(i).getMethod().getType().getName();
            if (classe.startsWith("java.") || classe.startsWith("it.unimi.")
                    || classe.startsWith("com.google.")) {
                continue;
            }
            chaine.append(vus++ == 0 ? "" : " <- ")
                    .append(classe.substring(classe.lastIndexOf('.') + 1))
                    .append('#').append(trames.get(i).getMethod().getName());
        }
        return chaine.toString();
    }

    /** Les boucles principales traversent presque tout : elles ne désignent aucun candidat. */
    private static Map<String, Long> sansLesRacines(Groupe g) {
        Map<String, Long> utiles = new HashMap<>(g.inclus);
        utiles.values().removeIf(n -> n * 10 >= g.total * 9);
        return utiles;
    }

    private static void afficher(String titre, Map<String, Long> comptes, long total) {
        System.out.println("-- " + titre);
        List<Map.Entry<String, Long>> tri = new ArrayList<>(comptes.entrySet());
        tri.sort(Map.Entry.<String, Long>comparingByValue().reversed());
        for (Map.Entry<String, Long> e : tri.subList(0, Math.min(LIGNES, tri.size()))) {
            System.out.printf("%7d %5.1f %%  %s%n",
                    e.getValue(), 100.0 * e.getValue() / total, e.getKey());
        }
    }
}

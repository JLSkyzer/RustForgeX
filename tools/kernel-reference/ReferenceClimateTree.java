import java.io.DataOutputStream;
import java.io.FileOutputStream;
import java.io.BufferedOutputStream;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;
import java.util.Random;
import java.util.function.Consumer;

import com.mojang.datafixers.util.Pair;

import net.minecraft.world.level.biome.Climate;
import net.minecraft.world.level.biome.OverworldBiomeBuilder;

/**
 * Référence du noyau de recherche de biome (voie A, ADR-082) : un arbre {@code Climate.RTree}
 * RÉEL, construit par le jeu, et les feuilles qu'il rend pour une suite de requêtes.
 *
 * <p>La recherche garde la dernière feuille trouvée (par fil) comme borne de départ : à égalité
 * de distance, elle l'emporte. La suite des requêtes est donc rejouée dans l'ordre, et l'état
 * fait partie de la référence.
 *
 * <p>Usage : {@code java -cp <classpath> ReferenceClimateTree.java synth|overworld <sortie.bin>}.
 *
 * <ul>
 *   <li>{@code synth} : des paramètres tirés au sort par ce programme ; c'est la fixture
 *       versionnée ;</li>
 *   <li>{@code overworld} : la table de biomes du jeu, interrogée par une marche régulière
 *       (sans cas extrêmes), puis chronométrée sur la JVM. Le fichier produit contient des
 *       données de Minecraft : il sert à mesurer sur cette machine ({@code rfx-bench climate})
 *       et ne se commite pas.</li>
 * </ul>
 *
 * Classpath : le jar client SRG de Forge 1.20.1 et les bibliothèques du jeu.
 * Les noms sont ceux de production (SRG) : m_186935_ est RTree.create, m_186930_ est search.
 */
public class ReferenceClimateTree {
    private static final int QUERIES = 4000;
    /** Assez de requêtes pour que le prédicteur de branchement n'apprenne pas la suite. */
    private static final int TIMED_QUERIES = 100_000;

    public static void main(String[] args) throws Exception {
        boolean jeu = args[0].equals("overworld");
        int requetes = jeu ? TIMED_QUERIES : QUERIES;
        Climate.TargetPoint[] cibles = new Climate.TargetPoint[requetes];
        List<Pair<Climate.ParameterPoint, Integer>> points = jeu
                ? overworld() : synthetic(new Random(20261204L), 500);
        Class<?> classeArbre = Class.forName("net.minecraft.world.level.biome.Climate$RTree");
        Method creer = classeArbre.getDeclaredMethod("m_186935_", List.class);
        creer.setAccessible(true);
        Object arbre = creer.invoke(null, points);
        Field champRacine = classeArbre.getDeclaredField("f_186910_");
        champRacine.setAccessible(true);
        Object racine = champRacine.get(arbre);

        // Numérotation en largeur : les enfants d'un nœud se suivent.
        List<Object> noeuds = new ArrayList<>();
        Map<Object, Integer> numeros = new IdentityHashMap<>();
        noeuds.add(racine);
        List<int[]> structure = new ArrayList<>();
        for (int i = 0; i < noeuds.size(); i++) {
            Object noeud = noeuds.get(i);
            numeros.put(noeud, i);
            if (noeud.getClass().getSimpleName().equals("SubTree")) {
                Object[] enfants = (Object[]) lire(noeud, noeud.getClass(), "f_186965_");
                structure.add(new int[] {noeuds.size(), enfants.length, -1});
                for (Object enfant : enfants) {
                    noeuds.add(enfant);
                }
            } else {
                structure.add(new int[] {0, 0, (Integer) lire(noeud, noeud.getClass(), "f_186948_")});
            }
        }

        Class<?> classeNoeud = Class.forName("net.minecraft.world.level.biome.Climate$RTree$Node");
        Class<?> classeMetrique = Class.forName("net.minecraft.world.level.biome.Climate$DistanceMetric");
        Method distance = classeNoeud.getDeclaredMethod("m_186959_", long[].class);
        distance.setAccessible(true);
        Object metrique = java.lang.reflect.Proxy.newProxyInstance(
                classeMetrique.getClassLoader(), new Class<?>[] {classeMetrique},
                (mandataire, methode, a) -> distance.invoke(a[0], new Object[] {a[1]}));
        Method chercher = classeArbre.getDeclaredMethod("m_186930_", Climate.TargetPoint.class, classeMetrique);
        chercher.setAccessible(true);
        Field champDernier = classeArbre.getDeclaredField("f_186911_");
        champDernier.setAccessible(true);
        ThreadLocal<?> dernier = (ThreadLocal<?>) champDernier.get(arbre);

        try (DataOutputStream sortie = new DataOutputStream(
                new BufferedOutputStream(new FileOutputStream(args[1])))) {
            sortie.writeInt(0x52465843); // "RFXC", gros-boutiste comme tout le fichier
            sortie.writeInt(noeuds.size());
            for (int i = 0; i < noeuds.size(); i++) {
                Object[] bornes = (Object[]) lire(noeuds.get(i), classeNoeud, "f_186956_");
                for (Object borne : bornes) {
                    Climate.Parameter p = (Climate.Parameter) borne;
                    sortie.writeLong(p.f_186813_());
                    sortie.writeLong(p.f_186814_());
                }
                for (int champ : structure.get(i)) {
                    sortie.writeInt(champ);
                }
            }
            Random hasard = new Random(40L);
            long[] cible = new long[6];
            sortie.writeInt(requetes);
            for (int q = 0; q < requetes; q++) {
                if (jeu) {
                    marcher(cible, q, hasard);
                } else {
                    deplacer(cible, q, hasard, noeuds, classeNoeud);
                }
                cibles[q] = new Climate.TargetPoint(
                        cible[0], cible[1], cible[2], cible[3], cible[4], cible[5]);
                Object valeur = chercher.invoke(arbre, cibles[q], metrique);
                for (long v : cible) {
                    sortie.writeLong(v);
                }
                Object feuille = dernier.get();
                sortie.writeInt(numeros.get(feuille));
                sortie.writeInt((Integer) valeur);
            }
        }
        System.out.println(points.size() + " points, " + noeuds.size() + " nœuds, " + requetes + " requêtes");
        if (jeu) {
            chronometrer(new Climate.ParameterList<>(points), cibles,
                    ArbrePlat.de(noeuds, structure, classeNoeud));
        }
    }

    /** Des quarts de chunk voisins : un petit pas, et de loin en loin un autre endroit. */
    private static void marcher(long[] cible, int q, Random hasard) {
        boolean ailleurs = q % 1536 == 0;
        for (int d = 0; d < 6; d++) {
            cible[d] = ailleurs || Math.abs(cible[d]) > 15000
                    ? hasard.nextInt(20001) - 10000
                    : cible[d] + hasard.nextInt(201) - 100;
        }
    }

    /**
     * Coût par requête sur la JVM, après chauffe : la recherche réelle du jeu, puis la part Java
     * d'une traversée par lot (écrire six {@code long}, relire un {@code int}) sans appel natif,
     * et enfin le témoin : l'algorithme du noyau, écrit en Java sur un arbre à plat. Il dit ce
     * qui, dans l'écart avec le jeu, tient à la forme des données et non au code natif.
     */
    private static void chronometrer(Climate.ParameterList<Integer> liste, Climate.TargetPoint[] cibles,
            ArbrePlat plat) {
        int n = cibles.length;
        double[] recherche = new double[25];
        double[] tampons = new double[25];
        double[] aPlat = new double[25];
        long[][] points = new long[n][];
        for (int i = 0; i < n; i++) {
            Climate.TargetPoint c = cibles[i];
            points[i] = new long[] {c.f_187003_(), c.f_187004_(), c.f_187005_(), c.f_187006_(),
                    c.f_187007_(), c.f_187008_(), 0L};
        }
        java.nio.ByteBuffer entree = java.nio.ByteBuffer.allocateDirect(n * 48)
                .order(java.nio.ByteOrder.nativeOrder());
        java.nio.ByteBuffer retour = java.nio.ByteBuffer.allocateDirect(n * 4)
                .order(java.nio.ByteOrder.nativeOrder());
        long temoin = 0;
        for (int rep = 0; rep < recherche.length; rep++) {
            long t0 = System.nanoTime();
            for (Climate.TargetPoint cible : cibles) {
                temoin += liste.m_186851_(cible);
            }
            long t1 = System.nanoTime();
            for (int i = 0; i < n; i++) {
                Climate.TargetPoint c = cibles[i];
                int a = i * 48;
                entree.putLong(a, c.f_187003_()).putLong(a + 8, c.f_187004_())
                        .putLong(a + 16, c.f_187005_()).putLong(a + 24, c.f_187006_())
                        .putLong(a + 32, c.f_187007_()).putLong(a + 40, c.f_187008_());
            }
            for (int i = 0; i < n; i++) {
                temoin += retour.getInt(i * 4);
            }
            long t2 = System.nanoTime();
            int derniere = -1;
            for (long[] point : points) {
                derniere = plat.chercher(point, derniere);
                temoin += plat.valeurs[derniere];
            }
            long t3 = System.nanoTime();
            aPlat[rep] = (t3 - t2) / (double) n;
            recherche[rep] = (t1 - t0) / (double) n;
            tampons[rep] = (t2 - t1) / (double) n;
        }
        resumer("jvm : recherche", recherche);
        resumer("jvm : tampons d'un lot", tampons);
        resumer("jvm : même algorithme à plat", aPlat);
        // La même suite doit rendre les mêmes valeurs, sans quoi la mesure ne compare rien.
        ThreadLocal<Integer> ecarts = ThreadLocal.withInitial(() -> 0);
        int derniere = -1;
        for (int i = 0; i < n; i++) {
            derniere = plat.chercher(points[i], derniere);
        }
        for (int i = 0; i < n; i++) {
            derniere = plat.chercher(points[i], derniere);
            if (plat.valeurs[derniere] != liste.m_186851_(cibles[i])) {
                ecarts.set(ecarts.get() + 1);
            }
        }
        System.out.println("jvm : écarts de l'arbre à plat avec le jeu : " + ecarts.get());
        System.out.println("témoin " + temoin);
    }

    /** L'arbre du noyau Rust, en Java : tableaux contigus, distance portée d'un niveau à l'autre. */
    private static final class ArbrePlat {
        private final long[] bornes;
        private final int[] premier;
        private final int[] nombre;
        final int[] valeurs;
        private int feuille;

        private ArbrePlat(int n) {
            bornes = new long[n * 14];
            premier = new int[n];
            nombre = new int[n];
            valeurs = new int[n];
        }

        static ArbrePlat de(List<Object> noeuds, List<int[]> structure, Class<?> classeNoeud)
                throws Exception {
            ArbrePlat a = new ArbrePlat(noeuds.size());
            for (int i = 0; i < noeuds.size(); i++) {
                Object[] b = (Object[]) lire(noeuds.get(i), classeNoeud, "f_186956_");
                for (int d = 0; d < 7; d++) {
                    a.bornes[i * 14 + d * 2] = ((Climate.Parameter) b[d]).f_186813_();
                    a.bornes[i * 14 + d * 2 + 1] = ((Climate.Parameter) b[d]).f_186814_();
                }
                a.premier[i] = structure.get(i)[0];
                a.nombre[i] = structure.get(i)[1];
                a.valeurs[i] = structure.get(i)[2];
            }
            return a;
        }

        /** Non réentrant : la feuille courante est un champ. */
        int chercher(long[] point, int derniere) {
            feuille = derniere;
            descendre(0, point, derniere < 0 ? Long.MAX_VALUE : distance(derniere, point));
            return feuille;
        }

        private long descendre(int noeud, long[] point, long meilleure) {
            for (int e = premier[noeud], fin = e + nombre[noeud]; e < fin; e++) {
                long proche = distance(e, point);
                if (meilleure <= proche) {
                    continue;
                }
                if (nombre[e] == 0) {
                    feuille = e;
                    meilleure = proche;
                } else {
                    int avant = feuille;
                    long trouvee = descendre(e, point, meilleure);
                    if (meilleure > trouvee) {
                        meilleure = trouvee;
                    } else {
                        feuille = avant;
                    }
                }
            }
            return meilleure;
        }

        private long distance(int noeud, long[] point) {
            long somme = 0;
            for (int d = 0, a = noeud * 14; d < 7; d++, a += 2) {
                long dessus = point[d] - bornes[a + 1];
                long ecart = dessus > 0 ? dessus : Math.max(bornes[a] - point[d], 0L);
                somme += ecart * ecart;
            }
            return somme;
        }
    }

    private static void resumer(String titre, double[] mesures) {
        double[] chaud = java.util.Arrays.copyOfRange(mesures, 10, mesures.length);
        java.util.Arrays.sort(chaud);
        System.out.printf("%s : %.1f ns/requête (min), %.1f (médiane), %.1f (max)%n",
                titre, chaud[0], chaud[chaud.length / 2], chaud[chaud.length - 1]);
    }

    /**
     * La requête suivante : le plus souvent un petit pas (des quarts de chunk voisins), parfois
     * un saut, parfois un point posé sur les bornes d'un nœud, là où les égalités de distance
     * se produisent, et rarement des valeurs extrêmes qui font déborder les carrés.
     */
    private static void deplacer(long[] cible, int q, Random hasard, List<Object> noeuds,
            Class<?> classeNoeud) throws Exception {
        if (q % 97 == 96) {
            for (int d = 0; d < 6; d++) {
                cible[d] = switch (hasard.nextInt(8)) {
                    case 0 -> Long.MIN_VALUE + hasard.nextInt(3);
                    case 1 -> Long.MAX_VALUE - hasard.nextInt(3);
                    default -> hasard.nextLong() >> (hasard.nextInt(3) * 16);
                };
            }
        } else if (q % 11 == 10) {
            Object noeud = noeuds.get(hasard.nextInt(noeuds.size()));
            Object[] bornes = (Object[]) lire(noeud, classeNoeud, "f_186956_");
            for (int d = 0; d < 6; d++) {
                Climate.Parameter p = (Climate.Parameter) bornes[d];
                cible[d] = (hasard.nextBoolean() ? p.f_186813_() : p.f_186814_()) + hasard.nextInt(3) - 1;
            }
        } else if (q % 53 == 0 || Math.abs(cible[0]) > 40000) {
            for (int d = 0; d < 6; d++) {
                cible[d] = hasard.nextInt(30001) - 15000;
            }
        } else {
            for (int d = 0; d < 6; d++) {
                cible[d] += hasard.nextInt(401) - 200;
            }
        }
    }

    private static Object lire(Object objet, Class<?> classe, String champ) throws Exception {
        Field f = classe.getDeclaredField(champ);
        f.setAccessible(true);
        return f.get(objet);
    }

    /**
     * Des boîtes sur une grille grossière, dont une dimension sur deux couvre toute l'étendue :
     * elles se recouvrent, comme celles du jeu, et un point tombe souvent à distance nulle de
     * plusieurs feuilles. C'est là que la dernière feuille trouvée décide.
     */
    private static List<Pair<Climate.ParameterPoint, Integer>> synthetic(Random hasard, int n) {
        List<Pair<Climate.ParameterPoint, Integer>> liste = new ArrayList<>();
        for (int i = 0; i < n; i++) {
            Climate.Parameter[] p = new Climate.Parameter[6];
            for (int d = 0; d < 6; d++) {
                boolean entiere = hasard.nextBoolean();
                long min = entiere ? -12000L : (hasard.nextInt(17) - 8) * 1500L;
                long max = entiere ? 12000L : min + hasard.nextInt(5) * 1500L;
                p[d] = new Climate.Parameter(min, max);
            }
            long decalage = hasard.nextInt(4) == 0 ? hasard.nextInt(3) * 1000L : 0L;
            liste.add(Pair.of(new Climate.ParameterPoint(p[0], p[1], p[2], p[3], p[4], p[5], decalage), i));
        }
        return liste;
    }

    private static List<Pair<Climate.ParameterPoint, Integer>> overworld() throws Exception {
        // La table nomme des biomes : le registre doit être amorcé (version, puis bootStrap).
        net.minecraft.SharedConstants.m_142977_();
        net.minecraft.server.Bootstrap.m_135870_();
        Constructor<OverworldBiomeBuilder> constructeur = OverworldBiomeBuilder.class.getDeclaredConstructor();
        constructeur.setAccessible(true);
        Method ajouter = OverworldBiomeBuilder.class.getDeclaredMethod("m_187175_", Consumer.class);
        ajouter.setAccessible(true);
        List<Pair<Climate.ParameterPoint, Integer>> liste = new ArrayList<>();
        Consumer<Pair<Climate.ParameterPoint, Object>> recevoir =
                paire -> liste.add(Pair.of(paire.getFirst(), liste.size()));
        ajouter.invoke(constructeur.newInstance(), recevoir);
        return liste;
    }
}

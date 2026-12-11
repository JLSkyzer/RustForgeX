package dev.rustforgex.analysis;

import java.io.IOException;
import java.util.Set;

/**
 * Les classes que cette installation peut charger, lues dans leurs archives.
 *
 * <p>Composant : C-07 (ADR-051). Maturité : {@code STABLE}.
 *
 * <p>Utilisée par un seul fil, celui de l'analyse ; jamais depuis le tick.
 */
public interface ClassLibrary extends AutoCloseable {

    /** Reçoit le contenu de chaque classe, une à une. */
    @FunctionalInterface
    interface ClassSink {
        /**
         * @param bytes contenu d'un fichier {@code .class}
         * @param gameLayer {@code true} pour une classe de la couche de départ (en jeu,
         *     Minecraft, Forge et les mods), {@code false} pour une couche parente
         * @return {@code false} pour arrêter le parcours
         */
        boolean accept(byte[] bytes, boolean gameLayer);

        /**
         * Une partie du parcours vient d'être entièrement parcourue (ADR-111). Une
         * bibliothèque sans découpage n'appelle jamais cette méthode.
         *
         * @param parts nombre de parties entièrement parcourues depuis la première
         * @return {@code false} pour arrêter le parcours
         */
        default boolean partDone(int parts) {
            return true;
        }
    }

    /**
     * Parcourt chaque classe une fois. Une classe masquée par une autre du même nom,
     * que la JVM ne chargerait pas, est sautée.
     *
     * @param sink destinataire
     * @return {@code true} si le parcours est allé à son terme
     * @throws IOException si une archive n'a pu être lue : le parcours est alors
     *     incomplet
     */
    boolean forEachClass(ClassSink sink) throws IOException;

    /**
     * Comme {@link #forEachClass(ClassSink)}, sans les parties déjà parcourues
     * (ADR-111). Le découpage et son ordre sont les mêmes d'un lancement à l'autre tant
     * que {@link #contentKey} rend la même empreinte.
     *
     * @param firstPart nombre de parties à sauter
     * @throws IOException si la bibliothèque ne sait pas sauter ces parties, ou si une
     *     archive n'a pu être lue
     */
    default boolean forEachClass(int firstPart, ClassSink sink) throws IOException {
        if (firstPart != 0) {
            throw new IOException("bibliothèque sans parties");
        }
        return forEachClass(sink);
    }

    /**
     * @param internalName nom interne de la classe
     * @return son contenu, ou {@code null} si elle est introuvable ou illisible
     */
    byte[] read(String internalName);

    /**
     * @return les classes qu'un access transformer ou un coremod modifie, en noms
     *     internes ({@link TransformedClasses})
     * @throws IOException si un fichier n'a pu être lu, ou si des transformations
     *     échappent au relevé (service de transformation inconnu, données de coremod
     *     introuvables, ADR-059) : l'analyse ne doit pas démarrer
     */
    Set<String> transformedClasses() throws IOException;

    /** Rend la main au budget du fil pendant un long travail. */
    @FunctionalInterface
    interface Pacer {
        /**
         * @param workNanos durée du travail fait depuis le dernier appel
         * @throws InterruptedException si le fil doit s'arrêter
         */
        void after(long workNanos) throws InterruptedException;
    }

    /**
     * @param pacer appelé au fil du travail
     * @return 32 octets qui changent dès que change un octet de ce dont ces classes sont
     *     lues (ADR-100)
     * @throws IOException si ce contenu ne peut être désigné avec certitude : rien ne
     *     doit alors être gardé d'un lancement à l'autre
     * @throws InterruptedException si le fil est interrompu
     */
    default byte[] contentKey(Pacer pacer) throws IOException, InterruptedException {
        throw new IOException("bibliothèque sans empreinte");
    }

    /** Ferme les archives. Ne lève pas. */
    @Override
    void close();
}

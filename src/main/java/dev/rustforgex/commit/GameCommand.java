package dev.rustforgex.commit;

/**
 * DM-16, côté Java : les commandes pour lesquelles un applicateur existe.
 *
 * <p>Composant : C-22. Cahier des charges : PARTIE 4.16. Décision : ADR-097.
 * Maturité : {@code EXPERIMENTAL}, appelé par personne.
 *
 * <p>Les autres genres de DM-16 (entités, paquets, rappels, commandes du SDK) n'ont pas
 * encore de forme applicable : ils n'ont pas de type ici, et un buffer qui en porterait
 * serait refusé.
 */
public sealed interface GameCommand {

    /** @return la dimension visée, par son indice dans la table de la partie */
    int dimension();

    /**
     * Pose un état de bloc.
     *
     * @param dimension dimension
     * @param x abscisse
     * @param y hauteur
     * @param z profondeur
     * @param stateId état posé, par son identifiant de registre
     * @param flags drapeaux de {@code Level.setBlock}, sur un octet
     */
    record SetBlock(int dimension, int x, int y, int z, int stateId, int flags)
            implements GameCommand {
    }

    /**
     * Programme une mise à jour du bloc en place.
     *
     * @param dimension dimension
     * @param x abscisse
     * @param y hauteur
     * @param z profondeur
     * @param delay délai, en ticks
     * @param priority priorité, de -3 à 3
     */
    record ScheduleTick(int dimension, int x, int y, int z, int delay, int priority)
            implements GameCommand {
    }

    /**
     * Marque un chunk à sauvegarder.
     *
     * @param dimension dimension
     * @param chunkX chunk, abscisse
     * @param chunkZ chunk, profondeur
     */
    record MarkChunkDirty(int dimension, int chunkX, int chunkZ) implements GameCommand {
    }
}

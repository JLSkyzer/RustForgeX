package dev.rustforgex.commit;

/**
 * Ce que les applicateurs demandent au monde, et rien de plus.
 *
 * <p>Composant : C-22. Décision : ADR-097. Maturité : {@code EXPERIMENTAL}.
 *
 * <p>Aucune de ces opérations ne doit provoquer un chargement de chunk (R-471), et toute
 * écriture passe par l'API publique du jeu (R-222, R-472).
 */
public interface WorldPort {

    /** @return {@code true} sur le fil autoritatif (INV-02) */
    boolean onAuthoritativeThread();

    /** @return {@code true} si le chunk est entièrement chargé, sans le charger */
    boolean isChunkLoaded(int dimension, int chunkX, int chunkZ);

    /** @return {@code true} si la position est dans les limites du monde */
    boolean isInWorld(int dimension, int x, int y, int z);

    /** @return {@code true} si l'identifiant désigne un état de bloc du registre */
    boolean isKnownState(int stateId);

    /** Pose un état de bloc par {@code Level.setBlock}. */
    void setBlock(int dimension, int x, int y, int z, int stateId, int flags);

    /** Programme une mise à jour du bloc en place. */
    void scheduleTick(int dimension, int x, int y, int z, int delay, int priority);

    /** Marque le chunk à sauvegarder. */
    void markChunkDirty(int dimension, int chunkX, int chunkZ);
}

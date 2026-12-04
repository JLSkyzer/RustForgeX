package dev.rustforgex.snapshot;

/**
 * Ce qu'une capture de blocs demande au monde, en lecture seule.
 *
 * <p>Composant : C-19. Décision : ADR-099. Maturité : {@code EXPERIMENTAL}.
 *
 * <p>Aucune de ces opérations ne doit charger ni générer un chunk (FM-27, T-284).
 */
public interface BlockSource {

    /** @return {@code true} sur le fil propriétaire du monde */
    boolean onOwnerThread();

    /** @return la première hauteur du monde */
    int minBuildHeight();

    /** @return la hauteur qui suit la dernière du monde */
    int maxBuildHeight();

    /** @return {@code true} si le chunk est entièrement chargé, sans le charger */
    boolean isChunkLoaded(int chunkX, int chunkZ);

    /** @return l'identifiant d'état du bloc ; le chunk doit être chargé */
    int stateIdAt(int x, int y, int z);
}
